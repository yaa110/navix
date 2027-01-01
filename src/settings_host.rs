//! Bridge between the `navix-settings` TUI crate and this application.
//!
//! The settings editor is generic over the schema (`ConfigMeta`) and reads
//! every manifest-owned lookup — the enum option registry, the sidebar
//! categories, the theme list/preview, and the keymap load/save hooks —
//! through [`navix_settings::Host`], so the crate never depends on `navix`
//! itself.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    fs::File,
    io::Write as _,
    path::{Path, PathBuf},
    process,
};

use anyhow::Result;
use cosmic_text::fontdb::Database;
use navix_settings::{ActionOutcome, CategoryAction, Host, KeymapData, KeymapEntry, ThemePreview};
use serde_json::json;
use strum::IntoEnumIterator as _;
use winit::keyboard::KeyCode;

use crate::{
    color::Color,
    gui::handlers::Action,
    linux_vm::paths::{delete_all_images_and_state, downloaded_ubuntu_version},
    manifest::{
        Config, DEFAULT_VM_CPUS, DEFAULT_VM_DISK_GB, DEFAULT_VM_MEMORY_MB, KeyBinding, KeyMapping,
        KeymapSpec, LinuxMachine, MAX_VM_DISK_GB, MIN_VM_CPUS, MIN_VM_DISK_GB, MIN_VM_MEMORY_MB,
        Spec as _, Theme, enum_variants, expand_tilde, host_max_cpus, host_max_memory_mb,
    },
    quick_terminal::controller,
};

/// Manifest-backed lookups for the `navix config` editor.
pub struct NavixHost;

impl Host for NavixHost {
    fn enum_variants(type_name: &str) -> Option<&'static [&'static str]> {
        enum_variants(type_name)
    }

    fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
        Config::categories()
    }

    fn theme_names() -> &'static [&'static str] {
        Theme::all()
    }

    fn adaptive_theme_name(dark_os: bool) -> &'static str {
        Theme::default_name_for_os(dark_os)
    }

    fn theme_preview(name: &str) -> ThemePreview {
        let theme = Theme::load(name);
        let n = &theme.palettes.normal;
        let b = &theme.palettes.bright;
        ThemePreview {
            background: to_rgb(&theme.surface.primary.background),
            foreground: to_rgb(&theme.surface.primary.foreground),
            selection_background: to_rgb(&theme.surface.selection.background),
            selection_foreground: to_rgb(&theme.surface.selection.foreground),
            cursor_background: to_rgb(&theme.surface.cursor.background),
            cursor_foreground: to_rgb(&theme.surface.cursor.foreground),
            normal: [
                to_rgb(&n.black),
                to_rgb(&n.red),
                to_rgb(&n.green),
                to_rgb(&n.yellow),
                to_rgb(&n.blue),
                to_rgb(&n.magenta),
                to_rgb(&n.cyan),
                to_rgb(&n.white),
            ],
            bright: [
                to_rgb(&b.black),
                to_rgb(&b.red),
                to_rgb(&b.green),
                to_rgb(&b.yellow),
                to_rgb(&b.blue),
                to_rgb(&b.magenta),
                to_rgb(&b.cyan),
                to_rgb(&b.white),
            ],
        }
    }

    fn default_value(path: &str) -> Option<String> {
        let val = match path {
            "theme" => "Inherit",
            "scale_factor" => "1.0",
            "window.decorations" => {
                if cfg!(target_os = "linux") {
                    "native"
                } else {
                    "custom"
                }
            },
            "window.toolbar" => "true",
            "window.maximized" => "true",
            "window.context_menu" => {
                if cfg!(target_os = "macos") {
                    "native"
                } else {
                    "custom"
                }
            },
            "tab.position" => "top",
            "tab.new_position" => "next",
            "tab.restore_history" => "pinned",
            "quick_terminal.enabled" => "false",
            "quick_terminal.shortcut" => "F12",
            "quick_terminal.position" => "top",
            "quick_terminal.tab_position" => "none",
            "quick_terminal.screen" => "mouse",
            "quick_terminal.animation" => "true",
            "quick_terminal.hide_on_focus_loss" => "true",
            "pane.border" => "compact",
            "pane.focused_color" => "foreground",
            "pane.resize_step" => "16",
            "pane.padding" => "8.0",
            "pane.equalize_mode" => "axis",
            "terminal.scrollback_size" => "16777216",
            "terminal.scroll_speed" => "1.0",
            "terminal.font_family.perso_arabic"
            | "terminal.font_family.latin"
            | "terminal.font_family.cjk" => "default",
            "terminal.font_size" => "14.0",
            "terminal.ligatures" => "true",
            "terminal.copy_on_select" => "false",
            "terminal.middle_click_paste" => "false",
            "terminal.close_confirmation" => "true",
            "terminal.cursor.shape" => "beam",
            "terminal.cursor.blink" => "true",
            "terminal.cursor.blink_interval" => "530ms",
            "terminal.cursor.thickness" => "1.0",
            "terminal.cursor.unfocused" => "hollow",
            "keymap" => "default",
            "linux_machine.linux" => "ubuntu",
            "linux_machine.download_url" => "",
            "linux_machine.storage_path" => {
                return Some(
                    LinuxMachine::default_storage_path()
                        .to_string_lossy()
                        .into_owned(),
                );
            },
            "linux_machine.cpus" => return Some(DEFAULT_VM_CPUS.to_string()),
            "linux_machine.memory_mb" => return Some(DEFAULT_VM_MEMORY_MB.to_string()),
            "linux_machine.disk_gb" => return Some(DEFAULT_VM_DISK_GB.to_string()),
            "linux_machine.mounts" => "[]",
            "linux_machine.persist_vm" => "true",
            "linux_machine.docker" => "false",
            _ => return None,
        };
        Some(val.to_owned())
    }

    fn validate_key_binding(input: &str) -> Result<String, String> {
        KeyBinding::parse_config(input).map(|binding| {
            if matches!(binding.key, KeyCode::Unidentified) {
                "None".to_owned()
            } else {
                binding.to_config_string()
            }
        })
    }

    fn on_config_saved(conf_path: &str) -> Result<()> {
        controller::sync_from_config(conf_path)
    }

    fn monospace_fonts() -> Result<Vec<String>, String> {
        let mut db = Database::new();
        db.load_system_fonts();
        if db.faces().next().is_none() {
            return Err("No system fonts were found".to_owned());
        }
        Ok(collect_monospace_families(db.faces().filter_map(|face| {
            face.families
                .first()
                .map(|(name, _)| (name.as_str(), face.monospaced))
        })))
    }

    fn load_keymap(
        _conf_path: &str,
        keymap_path: Option<&str>,
        mapping_override: Option<&str>,
    ) -> KeymapData {
        let explicit_path = keymap_path
            .map(str::trim)
            .filter(|p| !p.is_empty() && !is_default_keymap_sentinel(p));

        let (mut spec, file_path) = match explicit_path {
            Some(p) => match KeymapSpec::new(p) {
                Ok(s) => (s, p.to_owned()),
                Err(_) => (KeymapSpec::default(), p.to_owned()),
            },
            None => (KeymapSpec::default(), String::new()),
        };

        if let Some(m) = mapping_override {
            spec.mapping = KeyMapping::from_str_lossy(m);
        }

        let mut entries = Vec::new();
        for action in Action::iter() {
            if matches!(
                action,
                Action::PrefixMode | Action::PrefixInvalidCombination
            ) {
                continue;
            }
            #[cfg(not(target_os = "macos"))]
            if matches!(action, Action::TabNewLinux) {
                continue;
            }
            let default_binding = action
                .default_binding_for_mapping(&spec.mapping)
                .to_config_string();
            let binding = if let Some(custom) = spec.bindings.get(&action) {
                custom.to_config_string()
            } else if spec.inherit {
                default_binding.clone()
            } else {
                String::new()
            };
            entries.push(KeymapEntry {
                action_id: action.kebab_name(),
                label: action.label(),
                category: action.category().to_owned(),
                category_rank: action.category_rank(),
                binding,
                default_binding,
            });
        }

        entries.sort_by(|a, b| {
            a.category_rank
                .cmp(&b.category_rank)
                .then_with(|| a.label.cmp(&b.label))
        });

        KeymapData {
            mapping: spec.mapping.as_str().to_owned(),
            inherit: spec.inherit,
            prefix_key: spec.prefix_key.to_config_string(),
            file_path,
            entries,
        }
    }

    fn save_keymap(
        conf_path: &str,
        keymap_path: Option<&str>,
        data: &KeymapData,
    ) -> Result<String> {
        let target: PathBuf = match keymap_path
            .map(str::trim)
            .filter(|p| !p.is_empty() && !is_default_keymap_sentinel(p))
        {
            Some(p) => PathBuf::from(p),
            None => {
                let conf = Path::new(conf_path);
                match conf.parent().filter(|p| !p.as_os_str().is_empty()) {
                    Some(dir) => dir.join("keymap.yaml"),
                    None => PathBuf::from("keymap.yaml"),
                }
            },
        };

        let mut bindings = BTreeMap::new();
        for entry in &data.entries {
            if data.inherit {
                if entry.binding != entry.default_binding {
                    let val = if entry.binding.trim().is_empty() {
                        "None".to_owned()
                    } else {
                        entry.binding.clone()
                    };
                    bindings.insert(entry.action_id.clone(), val);
                }
            } else if !entry.binding.trim().is_empty() {
                bindings.insert(entry.action_id.clone(), entry.binding.clone());
            }
        }

        let prefix_key = if data.prefix_key.trim().is_empty() {
            "Ctrl KeyB".to_owned()
        } else {
            data.prefix_key.clone()
        };

        let doc = json!({
            "version": "1.0",
            "kind": "Keymap",
            "spec": {
                "inherit": data.inherit,
                "mapping": data.mapping,
                "prefix_key": prefix_key,
                "bindings": bindings,
            }
        });

        let out = serde_saphyr::to_string(&doc)?;
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let tmp = target.with_extension(format!("tmp.{}", process::id()));
        let mut f = File::create(&tmp)?;
        f.write_all(out.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &target)?;

        Ok(target.to_string_lossy().into_owned())
    }

    fn is_action_visible(action_id: &str, values: &BTreeMap<String, String>) -> bool {
        if action_id == "linux_machine.recreate_vm" {
            return values
                .get("linux_machine.persist_vm")
                .map(|v| !v.trim().eq_ignore_ascii_case("false"))
                .unwrap_or(true);
        }
        true
    }

    fn value_annotation(
        path: &str,
        _value: &str,
        values: &BTreeMap<String, String>,
    ) -> Option<String> {
        if path != "linux_machine.linux" {
            return None;
        }
        let storage = resolve_storage_dir_from_values(values);
        let version = downloaded_ubuntu_version(&storage)?;
        Some(format!("(Downloaded {version})"))
    }

    fn field_guide(path: &str, value: &str, _values: &BTreeMap<String, String>) -> Option<String> {
        if path == "linux_machine.docker" && value.trim().eq_ignore_ascii_case("true") {
            return Some(LinuxMachine::docker_host_guide().to_owned());
        }
        None
    }

    fn int_bounds(path: &str) -> Option<(i128, i128)> {
        match path {
            "linux_machine.cpus" => Some((i128::from(MIN_VM_CPUS), i128::from(host_max_cpus()))),
            "linux_machine.memory_mb" => Some((
                i128::from(MIN_VM_MEMORY_MB),
                i128::from(host_max_memory_mb()),
            )),
            "linux_machine.disk_gb" => {
                Some((i128::from(MIN_VM_DISK_GB), i128::from(MAX_VM_DISK_GB)))
            },
            _ => None,
        }
    }

    fn int_step(path: &str) -> Option<i128> {
        match path {
            "linux_machine.memory_mb" => Some(256),
            "linux_machine.cpus" | "linux_machine.disk_gb" => Some(1),
            _ => None,
        }
    }

    fn category_actions(category: &str) -> Vec<CategoryAction> {
        if cfg!(target_os = "macos") && category == "Linux Machine" {
            vec![
                CategoryAction {
                    id: "linux_machine.restart_vm",
                    label: "Restart VM",
                    description: "Restart the Ubuntu VM if it is currently running and reconnect active Linux tabs",
                },
                CategoryAction {
                    id: "linux_machine.recreate_vm",
                    label: "Recreate VM",
                    description: "Stop the VM, wipe all persisted VM state/files, start a clean VM, and reconnect active Linux tabs",
                },
                CategoryAction {
                    id: "linux_machine.delete_downloaded_images",
                    label: "Delete downloaded images",
                    description: "Stop the VM, remove all downloaded Ubuntu images and VM state, and turn off Docker always-on mode",
                },
            ]
        } else {
            Vec::new()
        }
    }

    fn run_action(
        action_id: &str,
        conf_path: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<ActionOutcome> {
        #[cfg(target_os = "macos")]
        {
            use crate::linux_vm::{
                client, paths::cleanup_instance_state, protocol::GuiControlRequest,
            };
            match action_id {
                "linux_machine.restart_vm" => {
                    return match client::send_gui_control_request(&GuiControlRequest::RestartVm)? {
                        Some(resp) => Ok(ActionOutcome::message(resp.message)),
                        None => Ok(ActionOutcome::message(
                            "Navix terminal is not running; cannot restart VM.",
                        )),
                    };
                },
                "linux_machine.recreate_vm" => {
                    return match client::send_gui_control_request(&GuiControlRequest::RecreateVm)? {
                        Some(resp) => Ok(ActionOutcome::message(resp.message)),
                        None => {
                            let storage = resolve_storage_dir_from_values(values);
                            cleanup_instance_state(&storage)?;
                            Ok(ActionOutcome::message(
                                "Cleared VM state; next launch will create a fresh VM.",
                            ))
                        },
                    };
                },
                "linux_machine.delete_downloaded_images" => {
                    let storage_raw = values
                        .get("linux_machine.storage_path")
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty() && s != "(unset)");
                    if let Some(resp) = client::send_gui_control_request(
                        &GuiControlRequest::DeleteDownloadedImages {
                            storage_path: storage_raw,
                        },
                    )? {
                        return Ok(ActionOutcome::message(resp.message)
                            .with_field("linux_machine.docker", "false"));
                    }
                    let storage = resolve_storage_dir_from_values(values);
                    let removed = delete_all_images_and_state(&storage)?;
                    let mut edits = BTreeMap::new();
                    edits.insert("linux_machine.docker".to_owned(), "false".to_owned());
                    let _ = navix_settings::save_config(conf_path, &edits);
                    let msg = if removed == 0 {
                        "No downloaded Ubuntu images or VM state were present.".to_owned()
                    } else {
                        format!(
                            "Deleted {removed} downloaded image/state item(s) from {}.",
                            storage.display()
                        )
                    };
                    return Ok(
                        ActionOutcome::message(msg).with_field("linux_machine.docker", "false")
                    );
                },
                _ => {},
            }
        }
        let _ = (action_id, conf_path, values, delete_all_images_and_state);
        anyhow::bail!("unknown settings action `{action_id}`")
    }
}

fn resolve_storage_dir_from_values(values: &BTreeMap<String, String>) -> PathBuf {
    match values
        .get("linux_machine.storage_path")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "(unset)")
    {
        Some(raw) => expand_tilde(raw),
        None => LinuxMachine::default_storage_path(),
    }
}

/// Filters/dedups/sorts system font families down to usable monospace names.
fn collect_monospace_families<'a>(faces: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut fonts = Vec::new();
    for (name, monospaced) in faces {
        if !monospaced {
            continue;
        }
        let name = name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case("default") {
            continue;
        }
        if seen.insert(name.to_ascii_lowercase()) {
            fonts.push(name.to_owned());
        }
    }
    fonts.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    fonts
}

fn is_default_keymap_sentinel(p: &str) -> bool {
    p.eq_ignore_ascii_case("default") || p == "data/keymap.yaml"
}

/// Converts a manifest color to 0–255 RGB components.
fn to_rgb(c: &Color) -> [u8; 3] {
    [
        (c.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::collect_monospace_families;

    #[test]
    fn test_collect_monospace_families_filters_dedups_and_sorts() {
        let fonts = collect_monospace_families([
            ("Menlo", true),
            ("Arial", false),
            ("Fira Code", true),
            ("menlo", true),
            ("  ", true),
            ("default", true),
        ]);
        assert_eq!(fonts, vec!["Fira Code", "Menlo"]);
    }
}

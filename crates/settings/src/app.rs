#[cfg(target_os = "macos")]
use std::process::Command;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    env, fs, io,
    io::{Stdout, stdout},
    marker::PhantomData,
    time::Duration,
};

use anyhow::Result;
use crossterm::{
    event::{
        self, Event, KeyCode, KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use navix_schema::{FieldKind, FieldMeta};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph,
        Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
    },
};
use serde_json::Value;

use crate::{
    CategoryAction, Host, ThemePreview,
    filter::rank_fields,
    format::{
        MountItem, category_icon, centered, format_display_value, format_modern_control,
        is_legacy_default_path, keycap, load_values, parse_map, parse_mounts, parse_seq,
        parse_swatch_color, serialize_mounts,
    },
    keymap_editor::{KeymapEditor, KeymapOutcome, crossterm_key_to_config},
    palette::Palette,
    save::{save_config, save_config_with_removals},
    theme_picker::{fuzzy_rank_themes, render_theme_picker},
    validate::{validate_pending_edit, validate_scalar},
};

/// Runs the fullscreen settings editor for `conf_path`.
pub fn run<H: Host>(
    conf_path: &str,
    fields: &[FieldMeta],
    categories: &[(&'static str, Vec<&'static str>)],
) -> Result<()> {
    let mut app = App::<H>::new(conf_path, fields, categories);
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    let _ = execute!(
        out,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let backend = CrosstermBackend::new(out);
    let mut term = Terminal::new(backend)?;
    let res = app.event_loop(&mut term);
    if app.recording_kitty_pushed {
        let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
    disable_raw_mode()?;
    execute!(term.backend_mut(), LeaveAlternateScreen)?;
    term.show_cursor()?;
    // Notify a hosting `navix` GUI (which polls the config mtime) that a save happened.
    if app.saved {
        println!("\x1b]1337;navix-config-saved={conf_path}\x07");
    }
    res
}

/// A visible row: category header or one selectable field.
#[derive(Clone, Copy)]
enum Row {
    Header,
    Field,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Browse,
    Filter,
    Edit,
    EnumPopup,
    FontPicker,
    ColorPopup,
    ListEdit,
    MapEdit,
    MountEdit,
    ThemePicker,
    KeyBindingCapture,
    KeymapEditor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SelectableItem {
    Field(usize),
    Action {
        category: usize,
        action: CategoryAction,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MountEditStep {
    Host,
    Guest,
}

struct Category {
    title: String,
    fields: Vec<usize>,
    actions: Vec<CategoryAction>,
}

struct App<H: Host> {
    conf_path: String,
    fields: Vec<FieldMeta>,
    cats: Vec<Category>,
    /// File values (dotted path → display string), reloaded after each save.
    file_values: BTreeMap<String, String>,
    /// Pending edits (dotted path → YAML snippet string).
    edited: BTreeMap<String, String>,
    /// Fields reset to their built-in default; persisted by deleting the key.
    unset: BTreeSet<String>,
    /// Validation errors (dotted path → message).
    errors: BTreeMap<String, String>,
    /// Visible selectable rows (fields and non-persisted category actions).
    visible: Vec<SelectableItem>,
    /// Flat rows for the current filter (headers + fields/actions).
    rows: Vec<Row>,
    /// Index into selectable rows.
    sel: usize,
    /// First visible row (manual page scroll).
    scroll: u16,
    mode: Mode,
    filter: String,
    /// Text buffer for Filter/Edit modes.
    buffer: String,
    /// Popup list state (enum options, color names, list/map/mount items).
    popup_sel: usize,
    /// For list/map/mount editors: working copy + which item is edited.
    scratch: Vec<String>,
    scratch_map: Vec<(String, String)>,
    scratch_mounts: Vec<MountItem>,
    /// Whether the scratch item editor is active inside list/map popups.
    scratch_edit: bool,
    /// Active text field inside the mount editor (`Host` or `Guest`).
    mount_edit_step: Option<MountEditStep>,
    /// Feedback message from the last executed category action `(message, is_error)`.
    action_status: Option<(String, bool)>,
    /// System monospace font choices (first entry is `default`).
    font_options: Vec<String>,
    /// Verbatim system-font loading error, shown in the picker when present.
    font_error: Option<String>,
    /// Fuzzy search query and selection state for the Theme Picker sub-page.
    theme_query: String,
    theme_sel: usize,
    theme_scroll: usize,
    /// Active Keymap Editor sub-page state.
    keymap_editor: Option<KeymapEditor>,
    /// Whether `REPORT_ALL_KEYS_AS_ESCAPE_CODES` is currently pushed for key recording.
    recording_kitty_pushed: bool,
    /// Detected OS/host dark state, used only to resolve `Inherit`.
    system_is_dark: bool,
    /// Cached UI color palette derived from the active saved theme's background luminance.
    palette: Palette,
    saved: bool,
    /// Host lookups are associated functions, so only the type is carried.
    _host: PhantomData<H>,
}

impl<H: Host> App<H> {
    fn new(
        conf_path: &str,
        fields: &[FieldMeta],
        categories: &[(&'static str, Vec<&'static str>)],
    ) -> Self {
        let index_of = |p: &str| fields.iter().position(|f| f.path == p);
        let cats = categories
            .iter()
            .filter_map(|(t, fs)| {
                let idx: Vec<usize> = fs.iter().filter_map(|p| index_of(p)).collect();
                let actions = H::category_actions(t);
                if idx.is_empty() && actions.is_empty() {
                    None
                } else {
                    Some(Category {
                        title: (*t).to_owned(),
                        fields: idx,
                        actions,
                    })
                }
            })
            .collect::<Vec<_>>();
        let file_values = load_values(conf_path);
        let mut app = Self {
            conf_path: conf_path.to_owned(),
            fields: fields.to_vec(),
            cats,
            file_values,
            edited: BTreeMap::new(),
            unset: BTreeSet::new(),
            errors: BTreeMap::new(),
            visible: Vec::new(),
            rows: Vec::new(),
            sel: 0,
            scroll: 0,
            mode: Mode::Browse,
            filter: String::new(),
            buffer: String::new(),
            popup_sel: 0,
            scratch: Vec::new(),
            scratch_map: Vec::new(),
            scratch_mounts: Vec::new(),
            scratch_edit: false,
            mount_edit_step: None,
            action_status: None,
            font_options: Vec::new(),
            font_error: None,
            theme_query: String::new(),
            theme_sel: 0,
            theme_scroll: 0,
            keymap_editor: None,
            recording_kitty_pushed: false,
            system_is_dark: detect_system_is_dark(),
            palette: Palette::from_preview(&ThemePreview::default()),
            saved: false,
            _host: PhantomData,
        };
        app.palette = app.compute_palette();
        app.rebuild();
        app
    }

    /// Effective values across all known fields (pending edit, file value, or default).
    fn current_values_map(&self) -> BTreeMap<String, String> {
        let mut values = BTreeMap::new();
        for f in &self.fields {
            let (val, _) = self.shown(f.path);
            if val != "(unset)" {
                values.insert(f.path.to_owned(), val);
            }
        }
        values
    }

    /// Rebuilds `visible` + `rows` from the fuzzy filter and conditional visibility.
    fn rebuild(&mut self) {
        let prev_item = self.visible.get(self.sel).cloned();
        let values = self.current_values_map();
        let filter_trimmed = self.filter.trim();
        let hits = rank_fields(&self.fields, &self.filter);
        let keep: BTreeSet<usize> = if filter_trimmed.is_empty() {
            self.fields
                .iter()
                .enumerate()
                .filter(|(_, f)| H::is_field_visible(f.path, &values))
                .map(|(i, _)| i)
                .collect()
        } else {
            hits.into_iter()
                .filter(|(_, f)| H::is_field_visible(f.path, &values))
                .map(|(_, f)| self.fields.iter().position(|x| x.path == f.path).unwrap())
                .collect()
        };
        let filter_lower = filter_trimmed.to_ascii_lowercase();
        self.visible.clear();
        self.rows.clear();
        for (ci, cat) in self.cats.iter().enumerate() {
            let cat_fields: Vec<usize> = cat
                .fields
                .iter()
                .copied()
                .filter(|i| keep.contains(i))
                .collect();
            let cat_actions: Vec<CategoryAction> = cat
                .actions
                .iter()
                .filter(|a| {
                    filter_lower.is_empty()
                        || a.label.to_ascii_lowercase().contains(&filter_lower)
                        || a.description.to_ascii_lowercase().contains(&filter_lower)
                        || cat.title.to_ascii_lowercase().contains(&filter_lower)
                })
                .cloned()
                .collect();
            if cat_fields.is_empty() && cat_actions.is_empty() {
                continue;
            }
            self.rows.push(Row::Header);
            for i in cat_fields {
                self.visible.push(SelectableItem::Field(i));
                self.rows.push(Row::Field);
            }
            for action in cat_actions {
                self.visible.push(SelectableItem::Action {
                    category: ci,
                    action,
                });
                self.rows.push(Row::Field);
            }
        }
        if let Some(prev) = prev_item
            && let Some(pos) = self.visible.iter().position(|item| *item == prev)
        {
            self.sel = pos;
            return;
        }
        let n = self.selectable().count();
        if n == 0 {
            self.sel = 0;
        } else {
            self.sel = self.sel.min(n - 1);
        }
    }

    fn selectable(&self) -> impl Iterator<Item = usize> + '_ {
        0..self.visible.len()
    }

    fn field_at_sel(&self) -> Option<&FieldMeta> {
        match self.visible.get(self.sel) {
            Some(SelectableItem::Field(i)) => self.fields.get(*i),
            _ => None,
        }
    }

    fn action_at_sel(&self) -> Option<&CategoryAction> {
        match self.visible.get(self.sel) {
            Some(SelectableItem::Action { action, .. }) => Some(action),
            _ => None,
        }
    }

    /// Returns the currently saved (active) value for `path`, ignoring unsaved edits.
    fn saved_value(&self, path: &str) -> String {
        if let Some(v) = self.file_values.get(path)
            && !v.trim().is_empty()
            && !is_legacy_default_path(path, v)
        {
            return v.clone();
        }
        H::default_value(path).unwrap_or_default()
    }

    /// Display value: pending edit, else file value (ignoring legacy `data/...`
    /// default paths), else host built-in default, else dim placeholder.
    fn shown(&self, path: &str) -> (String, bool) {
        if self.unset.contains(path) {
            return (
                H::default_value(path).unwrap_or_else(|| "(unset)".to_owned()),
                true,
            );
        }
        if let Some(v) = self.edited.get(path) {
            if is_font_default_edit(path, v) {
                return (
                    H::default_value(path).unwrap_or_else(|| "default".to_owned()),
                    true,
                );
            }
            return (v.clone(), true);
        }
        if let Some(v) = self.file_values.get(path)
            && !v.trim().is_empty()
            && !is_legacy_default_path(path, v)
        {
            return (v.clone(), false);
        }
        if let Some(def) = H::default_value(path) {
            return (def, false);
        }
        ("(unset)".to_owned(), false)
    }

    /// Returns true when `path` is currently using its built-in default value.
    fn is_using_default(&self, path: &str) -> bool {
        if self.unset.contains(path) {
            return true;
        }
        if let Some(value) = self.edited.get(path) {
            return is_font_default_edit(path, value);
        }
        !self.has_explicit_file_value(path) && H::default_value(path).is_some()
    }

    fn has_explicit_file_value(&self, path: &str) -> bool {
        self.file_values
            .get(path)
            .is_some_and(|v| !v.trim().is_empty() && !is_legacy_default_path(path, v))
    }

    fn set_edit(&mut self, path: &str, value: String) {
        self.unset.remove(path);
        self.errors.remove(path);
        self.action_status = None;
        self.edited.insert(path.to_owned(), value);
        self.rebuild();
    }

    /// Returns the explicit custom keymap path (if any), excluding built-in defaults.
    fn explicit_keymap_path(&self) -> Option<String> {
        if self.unset.contains("keymap") {
            return None;
        }
        let raw = self
            .edited
            .get("keymap")
            .or_else(|| self.file_values.get("keymap"))?;
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("default")
            || is_legacy_default_path("keymap", trimmed)
        {
            None
        } else {
            Some(trimmed.to_owned())
        }
    }

    fn is_dirty(&self, path: &str) -> bool {
        if self.unset.contains(path) {
            return self.has_explicit_file_value(path);
        }
        self.edited
            .get(path)
            .is_some_and(|v| !edit_matches_file(path, v, self.file_values.get(path)))
    }

    fn move_sel(&mut self, d: i32) {
        let n = self.visible.len() as i32;
        if n == 0 {
            return;
        }
        self.sel = (self.sel as i32 + d).rem_euclid(n) as usize;
    }

    fn do_save(&mut self) {
        // Validate every pending edit first; save is all-or-nothing.
        let mut problems = Vec::new();
        for (path, val) in &self.edited {
            let Some(meta) = self.fields.iter().find(|f| f.path == path.as_str()) else {
                continue;
            };
            if let Err(e) = validate_pending_edit::<H>(&meta.kind, val) {
                problems.push((path.clone(), e));
            }
        }
        if !problems.is_empty() {
            self.errors.clear();
            for (p, e) in &problems {
                self.errors.insert(p.clone(), e.clone());
            }
            return;
        }
        if save_config_with_removals(&self.conf_path, &self.edited, &self.unset).is_ok() {
            self.saved = true;
            self.errors.clear();
            self.unset.clear();
            self.file_values = load_values(&self.conf_path);
            // Drop edits now identical to the file (e.g. selecting the
            // Default font, which persists YAML `null`).
            let synced: Vec<String> = self
                .edited
                .iter()
                .filter(|(path, value)| {
                    edit_matches_file(path, value, self.file_values.get(path.as_str()))
                })
                .map(|(path, _)| path.clone())
                .collect();
            for path in synced {
                self.edited.remove(&path);
            }
            self.palette = self.compute_palette();
            let _ = H::on_config_saved(&self.conf_path);
        }
    }

    fn reset_field(&mut self, path: &str) {
        self.edited.remove(path);
        self.errors.remove(path);
        if H::default_value(path).is_some() {
            if self.has_explicit_file_value(path) {
                self.unset.insert(path.to_owned());
            } else {
                self.unset.remove(path);
            }
        } else {
            self.unset.remove(path);
        }
        if path == "theme" {
            self.palette = self.compute_palette();
        }
        self.rebuild();
    }

    fn reset_category(&mut self, ci: usize) {
        if let Some(cat) = self.cats.get(ci) {
            let paths: Vec<&'static str> = cat
                .fields
                .iter()
                .filter_map(|i| self.fields.get(*i).map(|f| f.path))
                .collect();
            for p in paths {
                self.reset_field(p);
            }
        }
    }

    fn start_font_picker(&mut self, current: &str) {
        self.font_options.clear();
        self.font_error = None;
        match H::monospace_fonts() {
            Ok(fonts) => self.font_options = font_picker_options(&fonts),
            Err(err) => self.font_error = Some(err),
        }
        self.popup_sel = if self.font_error.is_some() {
            0
        } else {
            self.font_options
                .iter()
                .position(|name| name.eq_ignore_ascii_case(current))
                .unwrap_or(0)
        };
        self.mode = Mode::FontPicker;
    }

    fn start_edit(&mut self) {
        if let Some(action) = self.action_at_sel().cloned() {
            let values = self.current_values_map();
            self.action_status = match H::run_action(action.id, &values) {
                Ok(msg) => Some((msg, false)),
                Err(err) => Some((format!("{err:#}"), true)),
            };
            self.rebuild();
            return;
        }
        let Some(meta) = self.field_at_sel().cloned() else {
            return;
        };
        let path = meta.path.to_owned();
        let (cur, _) = self.shown(&path);
        let cur = if cur == "(unset)" { String::new() } else { cur };
        match &meta.kind {
            FieldKind::Bool => {
                let next = if cur == "true" { "false" } else { "true" };
                self.set_edit(&path, next.to_owned());
            },
            FieldKind::Enum { .. } => {
                self.mode = Mode::EnumPopup;
                self.popup_sel = self
                    .enum_options()
                    .iter()
                    .position(|o| o.eq_ignore_ascii_case(&cur))
                    .unwrap_or(0);
            },
            FieldKind::Color => {
                self.mode = Mode::ColorPopup;
                self.popup_sel = 0;
                self.buffer.clear();
            },
            FieldKind::StringList => {
                self.scratch = parse_seq(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::ListEdit;
            },
            FieldKind::StringMap => {
                self.scratch_map = parse_map(&cur);
                self.popup_sel = 0;
                self.scratch_edit = false;
                self.buffer.clear();
                self.mode = Mode::MapEdit;
            },
            FieldKind::MountList => {
                self.scratch_mounts = parse_mounts(&cur);
                self.popup_sel = 0;
                self.mount_edit_step = None;
                self.buffer.clear();
                self.mode = Mode::MountEdit;
            },
            FieldKind::KeyBinding => {
                self.errors.remove(meta.path);
                self.mode = Mode::KeyBindingCapture;
            },
            _ if is_font_family_path(meta.path) => {
                self.start_font_picker(&cur);
            },
            _ if meta.path == "theme" => {
                self.theme_query.clear();
                self.theme_scroll = 0;
                let all = H::theme_names();
                self.theme_sel = all
                    .iter()
                    .position(|&name| name.eq_ignore_ascii_case(&cur))
                    .unwrap_or(0);
                self.mode = Mode::ThemePicker;
            },
            _ if meta.path == "keymap" => {
                let explicit = self.explicit_keymap_path();
                let data = H::load_keymap(&self.conf_path, explicit.as_deref(), None);
                self.keymap_editor = Some(KeymapEditor::new(data));
                self.mode = Mode::KeymapEditor;
            },
            _ => {
                self.buffer = cur;
                self.mode = Mode::Edit;
            },
        }
    }

    fn commit_edit(&mut self) {
        let Some(meta) = self.field_at_sel().cloned() else {
            self.mode = Mode::Browse;
            return;
        };
        let val = self.buffer.trim().to_owned();
        match validate_scalar::<H>(&meta.kind, &val) {
            Ok(canonical) => {
                self.set_edit(meta.path, canonical);
                self.mode = Mode::Browse;
            },
            Err(e) => {
                self.errors.insert(meta.path.to_owned(), e);
                // Stay in edit mode so the user can fix it.
            },
        }
    }

    fn enum_options(&self) -> Vec<String> {
        let Some(meta) = self.field_at_sel() else {
            return Vec::new();
        };
        match &meta.kind {
            FieldKind::Enum { type_name } => H::enum_variants(type_name)
                .unwrap_or(&[])
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn color_options(&self) -> Vec<String> {
        H::enum_variants("Tint")
            .unwrap_or(&[])
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }

    fn apply_enum_selection(&mut self) {
        let opts = self.enum_options();
        let Some(choice) = opts.get(self.popup_sel).cloned() else {
            self.mode = Mode::Browse;
            return;
        };
        if let Some(meta) = self.field_at_sel() {
            self.set_edit(meta.path, choice);
        }
        self.mode = Mode::Browse;
    }

    fn apply_color_selection(&mut self) {
        let opts = self.color_options();
        if let Some(choice) = opts.get(self.popup_sel).cloned() {
            if let Some(meta) = self.field_at_sel() {
                self.set_edit(meta.path, choice);
            }
            self.mode = Mode::Browse;
        } else {
            // "custom hex…" row → validate buffer as hex.
            let hex = self.buffer.trim().to_owned();
            let probe = FieldKind::Color;
            match validate_scalar::<H>(&probe, &hex) {
                Ok(canonical) if canonical.starts_with('#') => {
                    if let Some(meta) = self.field_at_sel() {
                        self.set_edit(meta.path, canonical);
                    }
                    self.mode = Mode::Browse;
                },
                _ => {
                    if let Some(meta) = self.field_at_sel() {
                        self.errors.insert(
                            meta.path.to_owned(),
                            "expected #rrggbb or #rrggbbaa".to_owned(),
                        );
                    }
                },
            }
        }
    }

    fn close_list_editor(&mut self) {
        if let Some(meta) = self.field_at_sel() {
            let text = serde_saphyr::to_string(&self.scratch).unwrap_or_default();
            self.set_edit(meta.path, text.trim().to_owned());
        }
        self.mode = Mode::Browse;
        self.scratch_edit = false;
    }

    fn close_map_editor(&mut self) {
        if let Some(meta) = self.field_at_sel() {
            let map: BTreeMap<String, String> = self.scratch_map.iter().cloned().collect();
            let text = serde_saphyr::to_string(&map).unwrap_or_default();
            self.set_edit(meta.path, text.trim().to_owned());
        }
        self.mode = Mode::Browse;
        self.scratch_edit = false;
    }

    fn close_mount_editor(&mut self) {
        if let Some(meta) = self.field_at_sel().cloned() {
            let text = serialize_mounts(&self.scratch_mounts);
            self.set_edit(meta.path, text);
        }
        self.mode = Mode::Browse;
        self.mount_edit_step = None;
    }

    #[allow(clippy::too_many_lines)]
    fn event_loop(&mut self, term: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
        loop {
            let want_record_kitty = self.mode == Mode::KeyBindingCapture
                || self
                    .keymap_editor
                    .as_ref()
                    .is_some_and(|e| e.recording.is_some());
            if want_record_kitty != self.recording_kitty_pushed {
                if want_record_kitty {
                    let _ = execute!(
                        term.backend_mut(),
                        PushKeyboardEnhancementFlags(
                            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                                | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                        )
                    );
                } else {
                    let _ = execute!(term.backend_mut(), PopKeyboardEnhancementFlags);
                }
                self.recording_kitty_pushed = want_record_kitty;
            }
            term.draw(|f| self.render(f))?;
            // Poll with a short timeout so live OS theme switches update the
            // settings palette while the `Inherit` theme is active.
            loop {
                if event::poll(Duration::from_millis(500))? {
                    break;
                }
                let configured = self.effective_theme_value();
                if configured.trim().is_empty() || configured.trim().eq_ignore_ascii_case("inherit")
                {
                    let now_dark = detect_system_is_dark();
                    if now_dark != self.system_is_dark {
                        self.system_is_dark = now_dark;
                        self.palette = self.compute_palette();
                        term.draw(|f| self.render(f))?;
                    }
                }
            }
            let Event::Key(k) = event::read()? else {
                continue;
            };
            match self.mode {
                Mode::Filter => match k.code {
                    KeyCode::Esc | KeyCode::Enter => self.mode = Mode::Browse,
                    KeyCode::Backspace => {
                        self.filter.pop();
                        self.rebuild();
                    },
                    KeyCode::Char(c) => {
                        self.filter.push(c);
                        self.rebuild();
                    },
                    _ => {},
                },
                Mode::Edit => match k.code {
                    KeyCode::Esc => self.mode = Mode::Browse,
                    KeyCode::Enter => self.commit_edit(),
                    KeyCode::Backspace => {
                        self.buffer.pop();
                    },
                    KeyCode::Char(c) => self.buffer.push(c),
                    _ => {},
                },
                Mode::EnumPopup => {
                    let n = self.enum_options().len();
                    match k.code {
                        KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
                        KeyCode::Enter => self.apply_enum_selection(),
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.popup_sel = self.popup_sel.saturating_sub(1);
                        },
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(1).min(n.saturating_sub(1));
                        },
                        _ => {},
                    }
                },
                Mode::FontPicker => {
                    let n = self.font_options.len();
                    match k.code {
                        KeyCode::Esc | KeyCode::Char('q') => {
                            self.mode = Mode::Browse;
                            self.font_error = None;
                        },
                        KeyCode::Enter => {
                            if self.font_error.is_none()
                                && let Some(choice) = self.font_options.get(self.popup_sel).cloned()
                                && let Some(meta) = self.field_at_sel()
                            {
                                let value = font_edit_value(&choice).to_owned();
                                self.set_edit(meta.path, value);
                            }
                            self.mode = Mode::Browse;
                            self.font_error = None;
                        },
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.popup_sel = self.popup_sel.saturating_sub(1);
                        },
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(1).min(n.saturating_sub(1));
                        },
                        KeyCode::PageUp => {
                            self.popup_sel = self.popup_sel.saturating_sub(10);
                        },
                        KeyCode::PageDown => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(10).min(n.saturating_sub(1));
                        },
                        KeyCode::Home => self.popup_sel = 0,
                        KeyCode::End => self.popup_sel = n.saturating_sub(1),
                        _ => {},
                    }
                },
                Mode::ColorPopup => {
                    let n = self.color_options().len() + 1; // + custom hex row
                    match k.code {
                        KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Browse,
                        KeyCode::Enter => self.apply_color_selection(),
                        KeyCode::Up => self.popup_sel = self.popup_sel.saturating_sub(1),
                        KeyCode::Down => {
                            self.popup_sel =
                                self.popup_sel.saturating_add(1).min(n.saturating_sub(1));
                        },
                        KeyCode::Char(c) if self.popup_sel + 1 == n => self.buffer.push(c),
                        KeyCode::Backspace if self.popup_sel + 1 == n => {
                            self.buffer.pop();
                        },
                        _ => {},
                    }
                },
                Mode::ListEdit => {
                    if self.list_popup_key(k.code) {
                        return Ok(());
                    }
                },
                Mode::MapEdit => {
                    if self.map_popup_key(k.code) {
                        return Ok(());
                    }
                },
                Mode::MountEdit => {
                    self.mount_popup_key(k.code);
                },
                Mode::ThemePicker => {
                    self.theme_picker_key(k.code, k.modifiers);
                },
                Mode::KeyBindingCapture => {
                    self.handle_key_capture(k.code, k.modifiers);
                },
                Mode::KeymapEditor => {
                    self.keymap_editor_key(k.code, k.modifiers);
                },
                Mode::Browse => match (k.code, k.modifiers) {
                    (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => {
                        if self.filter.is_empty() {
                            return Ok(());
                        }
                        self.filter.clear();
                        self.rebuild();
                    },
                    (KeyCode::Char('s'), m) if m.contains(KeyModifiers::CONTROL) => self.do_save(),
                    (KeyCode::Up, _) | (KeyCode::Char('k'), _) => self.move_sel(-1),
                    (KeyCode::Down, _) | (KeyCode::Char('j'), _) => self.move_sel(1),
                    (KeyCode::Left, _) | (KeyCode::Char('h'), _) => self.step_numeric(-1),
                    (KeyCode::Right, _) | (KeyCode::Char('l'), _) => self.step_numeric(1),
                    (KeyCode::Tab, _) => self.jump_category(1),
                    (KeyCode::BackTab, _) => self.jump_category(-1),
                    (KeyCode::PageUp, _) => self.move_sel(-10),
                    (KeyCode::PageDown, _) => self.move_sel(10),
                    (KeyCode::Char('g'), _) => {
                        self.sel = 0;
                    },
                    (KeyCode::Char('G'), _) => {
                        self.sel = self.visible.len().saturating_sub(1);
                    },
                    (KeyCode::Char('/'), _) => {
                        self.mode = Mode::Filter;
                    },
                    (KeyCode::Enter, _) | (KeyCode::Char('i'), _) => self.start_edit(),
                    (KeyCode::Char(' '), _) => {
                        // Quick toggle for booleans or trigger category action buttons.
                        if self.action_at_sel().is_some()
                            || self
                                .field_at_sel()
                                .is_some_and(|m| matches!(m.kind, FieldKind::Bool))
                        {
                            self.start_edit();
                        }
                    },
                    (KeyCode::Char('r'), _) => {
                        if let Some(meta) = self.field_at_sel() {
                            let path = meta.path.to_owned();
                            self.reset_field(&path);
                        }
                    },
                    (KeyCode::Char('R'), _) => {
                        if let Some(row) = self.current_row() {
                            self.reset_category(row);
                        }
                    },
                    _ => {},
                },
            }
        }
    }

    /// Category index of the currently selected row (for Shift+R / sidebar).
    fn current_row(&self) -> Option<usize> {
        match self.visible.get(self.sel)? {
            SelectableItem::Field(fi) => self.cats.iter().position(|c| c.fields.contains(fi)),
            SelectableItem::Action { category, .. } => Some(*category),
        }
    }

    fn mount_popup_key(&mut self, code: KeyCode) {
        if let Some(step) = self.mount_edit_step {
            match code {
                KeyCode::Esc => {
                    if let Some(item) = self.scratch_mounts.get(self.popup_sel)
                        && item.host.trim().is_empty()
                        && item.guest.trim().is_empty()
                    {
                        self.scratch_mounts.remove(self.popup_sel);
                        self.popup_sel = self
                            .popup_sel
                            .min(self.scratch_mounts.len().saturating_sub(1));
                    }
                    self.mount_edit_step = None;
                },
                KeyCode::Enter => match step {
                    MountEditStep::Host => {
                        if let Some(item) = self.scratch_mounts.get_mut(self.popup_sel) {
                            item.host = self.buffer.trim().to_owned();
                            self.buffer = item.guest.clone();
                        }
                        self.mount_edit_step = Some(MountEditStep::Guest);
                    },
                    MountEditStep::Guest => {
                        if let Some(item) = self.scratch_mounts.get_mut(self.popup_sel) {
                            item.guest = self.buffer.trim().to_owned();
                        }
                        self.mount_edit_step = None;
                    },
                },
                KeyCode::Backspace => {
                    self.buffer.pop();
                },
                KeyCode::Char(c) => self.buffer.push(c),
                _ => {},
            }
            return;
        }

        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_mount_editor(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.popup_sel = self.popup_sel.saturating_sub(1);
            },
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.scratch_mounts.len().saturating_sub(1);
                self.popup_sel = self.popup_sel.saturating_add(1).min(max);
            },
            KeyCode::Char('a') => {
                self.scratch_mounts.push(MountItem {
                    host: String::new(),
                    guest: "/mnt/".to_owned(),
                    mode: "ro".to_owned(),
                });
                self.popup_sel = self.scratch_mounts.len() - 1;
                self.buffer.clear();
                self.mount_edit_step = Some(MountEditStep::Host);
            },
            KeyCode::Char('d') => {
                if self.popup_sel < self.scratch_mounts.len() {
                    self.scratch_mounts.remove(self.popup_sel);
                    self.popup_sel = self
                        .popup_sel
                        .min(self.scratch_mounts.len().saturating_sub(1));
                }
            },
            KeyCode::Char('m') | KeyCode::Char(' ') => {
                if let Some(item) = self.scratch_mounts.get_mut(self.popup_sel) {
                    item.mode = if item.mode == "rw" {
                        "ro".to_owned()
                    } else {
                        "rw".to_owned()
                    };
                }
            },
            KeyCode::Enter if self.popup_sel < self.scratch_mounts.len() => {
                self.buffer = self.scratch_mounts[self.popup_sel].host.clone();
                self.mount_edit_step = Some(MountEditStep::Host);
            },
            _ => {},
        }
    }

    /// Keys for the string-list popup. Returns true when the app should quit (never).
    fn list_popup_key(&mut self, code: KeyCode) -> bool {
        if self.scratch_edit {
            match code {
                KeyCode::Esc | KeyCode::Enter => self.scratch_edit = false,
                KeyCode::Backspace => {
                    self.buffer.pop();
                },
                KeyCode::Char(c) => self.buffer.push(c),
                _ => {},
            }
            return false;
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_list_editor(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.popup_sel = self.popup_sel.saturating_sub(1);
            },
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.scratch.len().saturating_sub(1);
                self.popup_sel = self.popup_sel.saturating_add(1).min(max);
            },
            KeyCode::Char('a') => {
                self.scratch.push(String::new());
                self.popup_sel = self.scratch.len() - 1;
                self.buffer.clear();
                self.scratch_edit = true;
            },
            KeyCode::Char('d') => {
                if self.popup_sel < self.scratch.len() {
                    self.scratch.remove(self.popup_sel);
                    self.popup_sel = self.popup_sel.min(self.scratch.len().saturating_sub(1));
                }
            },
            KeyCode::Enter if self.popup_sel < self.scratch.len() => {
                self.buffer = self.scratch[self.popup_sel].clone();
                self.scratch_edit = true;
            },
            _ => {},
        }
        // Commit scratch edits live so Esc/close keeps them.
        let _ = code;
        false
    }

    /// Keys for the string-map popup. Returns true when the app should quit (never).
    fn map_popup_key(&mut self, code: KeyCode) -> bool {
        if self.scratch_edit {
            match code {
                KeyCode::Esc | KeyCode::Enter => {
                    // Finish editing the selected pair's value.
                    if let Some(pair) = self.scratch_map.get_mut(self.popup_sel) {
                        pair.1 = self.buffer.clone();
                    }
                    self.scratch_edit = false;
                },
                KeyCode::Backspace => {
                    self.buffer.pop();
                },
                KeyCode::Char(c) => self.buffer.push(c),
                _ => {},
            }
            return false;
        }
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_map_editor(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.popup_sel = self.popup_sel.saturating_sub(1);
            },
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.scratch_map.len().saturating_sub(1);
                self.popup_sel = self.popup_sel.saturating_add(1).min(max);
            },
            KeyCode::Char('a') => {
                self.scratch_map.push(("KEY".to_owned(), String::new()));
                self.popup_sel = self.scratch_map.len() - 1;
                self.buffer.clear();
                self.scratch_edit = true;
            },
            KeyCode::Char('d') => {
                if self.popup_sel < self.scratch_map.len() {
                    self.scratch_map.remove(self.popup_sel);
                    self.popup_sel = self.popup_sel.min(self.scratch_map.len().saturating_sub(1));
                }
            },
            KeyCode::Enter if self.popup_sel < self.scratch_map.len() => {
                self.buffer = self.scratch_map[self.popup_sel].1.clone();
                self.scratch_edit = true;
            },
            _ => {},
        }
        false
    }

    /// Steps the selected field inline via Left / Right.
    fn step_numeric(&mut self, dir: i32) {
        let Some(meta) = self.field_at_sel().cloned() else {
            return;
        };
        let (shown, _) = self.shown(meta.path);
        match &meta.kind {
            FieldKind::Bool => {
                self.start_edit();
            },
            FieldKind::Int { min, max } => {
                let lo = min.unwrap_or(0);
                let hi = max.unwrap_or(i128::MAX);
                let cur = shown.parse::<i128>().unwrap_or(lo);
                let step = if hi.saturating_sub(lo) >= 1000 {
                    100
                } else {
                    1
                };
                let next = cur.saturating_add(i128::from(dir) * step).clamp(lo, hi);
                self.set_edit(meta.path, next.to_string());
            },
            FieldKind::Float { min, max } => {
                let lo = min.unwrap_or(0.0);
                let hi = max.unwrap_or(100.0);
                let cur = shown.parse::<f64>().unwrap_or(lo);
                let step = if (hi - lo) <= 4.0 { 0.1 } else { 1.0 };
                let next = ((cur + f64::from(dir) * step) * 100.0).round() / 100.0;
                let clamped = next.clamp(lo, hi);
                self.set_edit(meta.path, format!("{clamped:.1}"));
            },
            FieldKind::Enum { type_name } => {
                let Some(options) = H::enum_variants(type_name) else {
                    return;
                };
                if let Some(next) = step_option(options, &shown, dir) {
                    self.set_edit(meta.path, next);
                }
            },
            FieldKind::Color => {
                let Some(options) = H::enum_variants("Tint") else {
                    return;
                };
                if let Some(next) = step_option(options, &shown, dir) {
                    self.set_edit(meta.path, next);
                }
            },
            FieldKind::Duration => {
                let Ok(current) = duration_str::parse(shown.trim()) else {
                    return;
                };
                let step_ms = 10u128;
                let current_ms = current.as_millis();
                let next_ms = if dir < 0 {
                    current_ms.saturating_sub(step_ms)
                } else {
                    current_ms.saturating_add(step_ms)
                };
                self.set_edit(meta.path, format!("{next_ms}ms"));
            },
            _ => {},
        }
    }

    /// Jumps selection to the first field of the next/previous visible category.
    fn jump_category(&mut self, dir: i32) {
        if self.visible.is_empty() {
            return;
        }
        let mut cat_starts: Vec<usize> = Vec::new();
        for (ci, cat) in self.cats.iter().enumerate() {
            if let Some(pos) = self.visible.iter().position(|item| match item {
                SelectableItem::Field(fi) => cat.fields.contains(fi),
                SelectableItem::Action { category, .. } => *category == ci,
            }) {
                cat_starts.push(pos);
            }
        }
        if cat_starts.is_empty() {
            return;
        }
        let cur_idx = cat_starts
            .iter()
            .rposition(|&start| start <= self.sel)
            .unwrap_or(0);
        let next_idx = (cur_idx as i32 + dir).rem_euclid(cat_starts.len() as i32) as usize;
        self.sel = cat_starts[next_idx];
    }

    fn theme_picker_matches(&self) -> Vec<&'static str> {
        fuzzy_rank_themes::<H>(&self.theme_query)
    }

    fn theme_picker_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let matches = self.theme_picker_matches();
        let n = matches.len();
        match (code, mods) {
            (KeyCode::Esc, _) => {
                self.mode = Mode::Browse;
            },
            (KeyCode::Enter, _) => {
                if let Some(&chosen) = matches.get(self.theme_sel)
                    && let Some(meta) = self.field_at_sel()
                {
                    self.set_edit(meta.path, chosen.to_owned());
                    self.palette = self.compute_palette();
                }
                self.mode = Mode::Browse;
            },
            (KeyCode::Up, _) => {
                self.theme_sel = self.theme_sel.saturating_sub(1);
            },
            (KeyCode::Down, _) => {
                if n > 0 {
                    self.theme_sel = (self.theme_sel + 1).min(n - 1);
                }
            },
            (KeyCode::PageUp, _) => {
                self.theme_sel = self.theme_sel.saturating_sub(10);
            },
            (KeyCode::PageDown, _) => {
                if n > 0 {
                    self.theme_sel = (self.theme_sel + 10).min(n - 1);
                }
            },
            (KeyCode::Char('u'), m) if m.contains(KeyModifiers::CONTROL) => {
                self.theme_query.clear();
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            (KeyCode::Backspace, _) => {
                self.theme_query.pop();
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            (KeyCode::Char(c), m) if !m.contains(KeyModifiers::CONTROL) => {
                self.theme_query.push(c);
                self.theme_sel = 0;
                self.theme_scroll = 0;
            },
            _ => {},
        }
    }

    fn handle_key_capture(&mut self, code: KeyCode, mods: KeyModifiers) {
        let Some(meta) = self.field_at_sel().cloned() else {
            self.mode = Mode::Browse;
            return;
        };
        let path = meta.path.to_owned();
        if code == KeyCode::Esc {
            self.errors.remove(&path);
            self.mode = Mode::Browse;
            return;
        }
        if matches!(code, KeyCode::Backspace | KeyCode::Delete) && mods.is_empty() {
            self.set_edit(&path, "None".to_owned());
            self.mode = Mode::Browse;
            return;
        }
        let Some(raw) = crossterm_key_to_config(code, mods) else {
            self.errors
                .insert(path.clone(), "unsupported shortcut key".to_owned());
            return;
        };
        match H::validate_key_binding(&raw) {
            Ok(canonical) => {
                self.set_edit(&path, canonical);
                self.mode = Mode::Browse;
            },
            Err(err) => {
                self.errors.insert(path.clone(), err);
            },
        }
    }

    fn keymap_editor_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        let explicit = self.explicit_keymap_path();
        let outcome = match self.keymap_editor.as_mut() {
            Some(editor) => {
                editor.handle_key::<H>(code, mods, &self.conf_path, explicit.as_deref())
            },
            None => KeymapOutcome::Close,
        };
        match outcome {
            KeymapOutcome::Stay => {},
            KeymapOutcome::Save => {
                if let Some(editor) = self.keymap_editor.as_mut() {
                    match H::save_keymap(&self.conf_path, explicit.as_deref(), &editor.data) {
                        Ok(saved_path) => {
                            editor.data.file_path = saved_path.clone();
                            // Ensure `spec.keymap` in `config.yaml` points to the saved keymap file
                            // and trigger live reload in the hosting GUI window.
                            let mut cfg_edit = BTreeMap::new();
                            cfg_edit.insert("keymap".to_owned(), saved_path.clone());
                            if let Err(err) = save_config(&self.conf_path, &cfg_edit) {
                                editor.status =
                                    format!("Saved keymap, but config update failed: {err:#}");
                            } else {
                                self.saved = true;
                                self.file_values = load_values(&self.conf_path);
                                self.edited.remove("keymap");
                                self.unset.remove("keymap");
                                let _ = H::on_config_saved(&self.conf_path);
                                if !editor.status.starts_with("Saved ") {
                                    editor.status = format!("✓ Saved to {saved_path}");
                                }
                            }
                        },
                        Err(err) => {
                            editor.status = format!("Save failed: {err:#}");
                        },
                    }
                }
            },
            KeymapOutcome::Close => {
                self.keymap_editor = None;
                self.mode = Mode::Browse;
            },
        }
    }

    fn effective_theme_value(&self) -> String {
        if self.unset.contains("theme") {
            return "Inherit".to_owned();
        }
        if let Some(value) = self.edited.get("theme") {
            return value.clone();
        }
        self.saved_value("theme")
    }

    fn effective_theme_name(&self) -> String {
        let configured = self.effective_theme_value();
        let trimmed = configured.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("inherit") {
            H::adaptive_theme_name(self.system_is_dark).to_owned()
        } else {
            trimmed.to_owned()
        }
    }

    /// Builds the settings TUI palette from the active terminal theme preview.
    fn compute_palette(&self) -> Palette {
        let theme_name = self.effective_theme_name();
        Palette::from_preview(&H::theme_preview(&theme_name))
    }

    #[allow(clippy::too_many_lines)]
    fn render(&mut self, f: &mut ratatui::Frame) {
        let p = self.palette;
        if self.mode == Mode::ThemePicker {
            self.render_theme_picker(f, &p);
            return;
        }
        if self.mode == Mode::KeymapEditor {
            if let Some(editor) = self.keymap_editor.as_mut() {
                editor.render_with_palette(f, &p);
            }
            return;
        }

        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Length(1),
            ])
            .split(area);

        // Modern header bar with title badge, search pill, and dirty status pill.
        let dirty = self
            .unset
            .iter()
            .filter(|path| self.has_explicit_file_value(path))
            .count()
            + self
                .edited
                .iter()
                .filter(|(path, value)| {
                    !edit_matches_file(path, value, self.file_values.get(path.as_str()))
                })
                .count();
        let header_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(30), Constraint::Length(32)])
            .split(chunks[0]);

        let title = Line::from(vec![
            Span::styled(
                " ⚙ NAVIX SETTINGS ",
                Style::default()
                    .fg(p.accent_fg)
                    .bg(p.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}  ", self.conf_path),
                Style::default().fg(p.text_muted),
            ),
            if dirty > 0 {
                Span::styled(
                    format!(" ● {dirty} unsaved "),
                    Style::default()
                        .fg(p.warn_fg)
                        .bg(p.warn)
                        .add_modifier(Modifier::BOLD),
                )
            } else if self.saved {
                Span::styled(
                    " ✓ saved ",
                    Style::default()
                        .fg(p.accent_fg)
                        .bg(p.accent)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(" ✓ clean ", Style::default().fg(p.accent))
            },
        ]);
        f.render_widget(
            Paragraph::new(title).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(p.border)),
            ),
            header_chunks[0],
        );

        let search_active = self.mode == Mode::Filter;
        let search_line = if search_active {
            Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{}▌", self.filter), Style::default().fg(p.text)),
            ])
        } else if !self.filter.is_empty() {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(p.accent)),
                Span::styled(self.filter.clone(), Style::default().fg(p.text)),
                Span::styled(
                    format!(" ({}/{})", self.visible.len(), self.fields.len()),
                    Style::default().fg(p.text_muted),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(" / ", Style::default().fg(p.text_muted)),
                Span::styled("Search settings…", Style::default().fg(p.text_muted)),
            ])
        };
        f.render_widget(
            Paragraph::new(search_line).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(if search_active {
                        p.accent
                    } else {
                        p.border
                    })),
            ),
            header_chunks[1],
        );

        // Main body: left category sidebar (on >= 76 cols) + right form & inspector.
        let body = chunks[1];
        let right_area = if body.width >= 76 {
            let split = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(24), Constraint::Min(40)])
                .split(body);
            self.render_sidebar(f, split[0], &p);
            split[1]
        } else {
            body
        };

        let right_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(6), Constraint::Length(5)])
            .split(right_area);

        self.render_fields_pane(f, right_chunks[0], &p);
        self.render_inspector(f, right_chunks[1], &p);

        if self.mode == Mode::EnumPopup {
            self.render_enum_popup(f, area, &p);
        } else if self.mode == Mode::ColorPopup {
            self.render_color_popup(f, area, &p);
        } else if self.mode == Mode::ListEdit {
            self.render_list_popup(f, area, &p);
        } else if self.mode == Mode::MapEdit {
            self.render_map_popup(f, area, &p);
        } else if self.mode == Mode::MountEdit {
            self.render_mount_popup(f, area, &p);
        } else if self.mode == Mode::FontPicker {
            self.render_font_popup(f, area, &p);
        }

        // Modern keycap footer bar.
        let footer = if self.mode == Mode::Filter {
            Line::from(vec![
                keycap(" Type ", &p),
                Span::styled(" filter  ", Style::default().fg(p.text_muted)),
                keycap(" Enter/Esc ", &p),
                Span::styled(" done", Style::default().fg(p.text_muted)),
            ])
        } else if self.mode == Mode::Edit {
            Line::from(vec![
                keycap(" Enter ", &p),
                Span::styled(" apply  ", Style::default().fg(p.text_muted)),
                keycap(" Esc ", &p),
                Span::styled(" cancel  ", Style::default().fg(p.text_muted)),
                Span::styled(
                    format!("│  editing: {}▌", self.buffer),
                    Style::default().fg(p.info),
                ),
            ])
        } else {
            Line::from(vec![
                keycap(" ↑↓ ", &p),
                Span::styled(" move ", Style::default().fg(p.text_muted)),
                keycap(" ◄► ", &p),
                Span::styled(" step ", Style::default().fg(p.text_muted)),
                keycap(" Tab ", &p),
                Span::styled(" section ", Style::default().fg(p.text_muted)),
                keycap(" Enter ", &p),
                Span::styled(" edit ", Style::default().fg(p.text_muted)),
                keycap(" Space ", &p),
                Span::styled(" toggle ", Style::default().fg(p.text_muted)),
                keycap(" Ctrl+S ", &p),
                Span::styled(" save ", Style::default().fg(p.text_muted)),
                keycap(" r/R ", &p),
                Span::styled(" reset ", Style::default().fg(p.text_muted)),
                keycap(" q ", &p),
                Span::styled(" quit", Style::default().fg(p.text_muted)),
            ])
        };
        f.render_widget(Paragraph::new(footer), chunks[2]);
    }

    fn render_sidebar(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let active_cat = self.current_row();
        let mut items = Vec::with_capacity(self.cats.len());
        for (ci, cat) in self.cats.iter().enumerate() {
            let count = cat
                .fields
                .iter()
                .filter(|fi| self.visible.contains(&SelectableItem::Field(**fi)))
                .count();
            let dirty = cat
                .fields
                .iter()
                .any(|&fi| self.fields.get(fi).is_some_and(|m| self.is_dirty(m.path)));
            let is_active = active_cat == Some(ci);
            let icon = category_icon(&cat.title);
            let bar = if is_active { "▎" } else { " " };
            let dot = if dirty { "●" } else { " " };
            let spans = vec![
                Span::styled(
                    bar,
                    Style::default().fg(if is_active { p.accent } else { p.border }),
                ),
                Span::styled(
                    format!(" {icon} "),
                    Style::default().fg(if is_active { p.accent } else { p.text_muted }),
                ),
                Span::styled(
                    format!("{:<12}", cat.title),
                    Style::default()
                        .fg(if is_active {
                            p.text
                        } else if count == 0 {
                            p.border
                        } else {
                            p.text_secondary
                        })
                        .add_modifier(if is_active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    format!("{dot} {count:>2}"),
                    Style::default().fg(if dirty { p.warn } else { p.text_muted }),
                ),
            ];
            let mut item = ListItem::new(Line::from(spans));
            if is_active {
                item = item.style(Style::default().bg(p.sel_bg));
            }
            items.push(item);
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .title(Span::styled(
                " Categories ",
                Style::default()
                    .fg(p.text_muted)
                    .add_modifier(Modifier::BOLD),
            ));
        f.render_widget(List::new(items).block(block), area);
    }

    #[allow(clippy::too_many_lines)]
    fn render_fields_pane(&mut self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .padding(Padding::horizontal(1))
            .title(Span::styled(
                " Settings ",
                Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        f.render_widget(block, area);

        if self.visible.is_empty() {
            let msg = Paragraph::new("No matching settings — press Esc to clear filter.")
                .style(Style::default().fg(p.text_muted));
            f.render_widget(msg, inner);
            return;
        }

        let values = self.current_values_map();
        let mut items: Vec<ListItem<'static>> = Vec::new();
        let mut selected_visual_idx: usize = 0;

        for (ci, cat) in self.cats.iter().enumerate() {
            let cat_fields: Vec<usize> = cat
                .fields
                .iter()
                .copied()
                .filter(|fi| self.visible.contains(&SelectableItem::Field(*fi)))
                .collect();
            let cat_actions: Vec<CategoryAction> = cat
                .actions
                .iter()
                .filter(|action| {
                    self.visible.contains(&SelectableItem::Action {
                        category: ci,
                        action: (*action).clone(),
                    })
                })
                .cloned()
                .collect();
            if cat_fields.is_empty() && cat_actions.is_empty() {
                continue;
            }
            let header = Line::from(vec![
                Span::styled(
                    format!(
                        "{} {} ",
                        category_icon(&cat.title),
                        cat.title.to_uppercase()
                    ),
                    Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "─".repeat(inner.width.saturating_sub(cat.title.len() as u16 + 6) as usize),
                    Style::default().fg(p.divider),
                ),
            ]);
            items.push(ListItem::new(header));

            for fi in cat_fields {
                let field = &self.fields[fi];
                let (val, is_edit) = self.shown(field.path);
                let dirty = self.is_dirty(field.path);
                let err = self.errors.get(field.path);
                let sel_no = self
                    .visible
                    .iter()
                    .position(|v| *v == SelectableItem::Field(fi));
                let selected = sel_no.is_some_and(|s| s == self.sel);
                if selected {
                    selected_visual_idx = items.len();
                }

                let mut spans = vec![
                    Span::styled(
                        if selected { "▸ " } else { "  " },
                        Style::default().fg(p.accent),
                    ),
                    Span::styled(if dirty { "● " } else { "  " }, Style::default().fg(p.warn)),
                    Span::styled(
                        format!("{:<22}", field.display_name),
                        Style::default()
                            .fg(if selected { p.text } else { p.text_secondary })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ];

                if self.mode == Mode::KeyBindingCapture && selected {
                    spans.push(Span::styled(
                        " [ press shortcut… (Esc cancel · ⌫ clear) ]",
                        Style::default().fg(p.info).add_modifier(Modifier::BOLD),
                    ));
                } else if self.mode == Mode::Edit && selected {
                    spans.push(Span::styled(
                        format!(" [ {}▌ ]", self.buffer),
                        Style::default().fg(p.info).add_modifier(Modifier::BOLD),
                    ));
                } else if field.path == "keymap" {
                    let is_def = self.is_using_default("keymap");
                    let badge = if is_def {
                        " [ ⌨ default · edit shortcuts ▸ ] "
                    } else {
                        " [ ⌨ custom · edit shortcuts ▸ ] "
                    };
                    spans.push(Span::styled(
                        badge,
                        Style::default()
                            .fg(if is_def { p.accent } else { p.info })
                            .add_modifier(Modifier::BOLD),
                    ));
                } else if field.path == "theme" {
                    let is_def = self.is_using_default(field.path);
                    spans.push(Span::styled(" [ ◈ ", Style::default().fg(p.accent)));
                    spans.push(Span::styled(
                        val.clone(),
                        Style::default().fg(if is_edit { p.warn } else { p.text }),
                    ));
                    spans.push(Span::styled(" ▸ ]", Style::default().fg(p.text_muted)));
                    if is_def {
                        spans.push(Span::styled("  default", Style::default().fg(p.text_muted)));
                    }
                } else if is_font_family_path(field.path) {
                    spans.push(Span::styled(" [ ▾ ", Style::default().fg(p.text_muted)));
                    spans.push(Span::styled(
                        val.clone(),
                        Style::default().fg(if is_edit { p.warn } else { p.text }),
                    ));
                    spans.push(Span::styled(" ]", Style::default().fg(p.text_muted)));
                } else {
                    let mut display_val = format_display_value(field.path, &val);
                    if let Some(note) = H::value_annotation(field.path, &val, &values) {
                        display_val = format!("{display_val} {note}");
                    }
                    spans.extend(format_modern_control(&field.kind, &display_val, is_edit, p));
                    if self.is_using_default(field.path) {
                        spans.push(Span::styled("  default", Style::default().fg(p.text_muted)));
                    }
                }

                if let Some(e) = err {
                    spans.push(Span::styled(
                        format!("  ✗ {e}"),
                        Style::default().fg(p.error),
                    ));
                }

                let mut item = ListItem::new(Line::from(spans));
                if selected {
                    item = item.style(Style::default().bg(p.sel_bg));
                }
                items.push(item);
            }

            for action in cat_actions {
                let target = SelectableItem::Action {
                    category: ci,
                    action: action.clone(),
                };
                let selected = self
                    .visible
                    .iter()
                    .position(|v| *v == target)
                    .is_some_and(|s| s == self.sel);
                if selected {
                    selected_visual_idx = items.len();
                }
                let spans = vec![
                    Span::styled(
                        if selected { "▸ " } else { "  " },
                        Style::default().fg(p.accent),
                    ),
                    Span::styled("  ", Style::default()),
                    Span::styled(
                        format!("[ {} ]", action.label),
                        Style::default()
                            .fg(if selected { p.accent_fg } else { p.warn })
                            .bg(if selected { p.warn } else { p.pill_bg })
                            .add_modifier(Modifier::BOLD),
                    ),
                ];
                let mut item = ListItem::new(Line::from(spans));
                if selected {
                    item = item.style(Style::default().bg(p.sel_bg));
                }
                items.push(item);
            }
        }

        let total_items = items.len();
        let mut state = ListState::default();
        state.select(Some(selected_visual_idx));
        // Keep viewport scroll centered around selection.
        let view_h = inner.height as usize;
        if view_h > 0 && selected_visual_idx >= self.scroll as usize + view_h {
            self.scroll = (selected_visual_idx + 1).saturating_sub(view_h) as u16;
        } else if selected_visual_idx < self.scroll as usize {
            self.scroll = selected_visual_idx as u16;
        }
        *state.offset_mut() = self.scroll as usize;

        f.render_stateful_widget(List::new(items), inner, &mut state);

        if total_items > view_h {
            let mut sb_state = ScrollbarState::new(total_items).position(selected_visual_idx);
            let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .thumb_style(Style::default().fg(p.accent))
                .track_style(Style::default().fg(p.track));
            f.render_stateful_widget(sb, area, &mut sb_state);
        }
    }

    fn render_inspector(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let lines = if let Some(field) = self.field_at_sel() {
            let constraint = if is_font_family_path(field.path) {
                "font family  (Enter to choose a system monospace font)".to_owned()
            } else if field.path == "keymap" {
                "keymap  (Enter to open interactive shortcut editor)".to_owned()
            } else if field.path == "theme" {
                "theme  (Enter to open theme picker with live preview)".to_owned()
            } else {
                match &field.kind {
                    FieldKind::Int {
                        min: Some(lo),
                        max: Some(hi),
                    } => format!("int  {lo}..={hi}  (◄► to step)"),
                    FieldKind::Float {
                        min: Some(lo),
                        max: Some(hi),
                    } => format!("float  {lo}..={hi}  (◄► to step)"),
                    FieldKind::Bool => "bool  (Space / ◄► to toggle)".to_owned(),
                    FieldKind::Enum { .. } => "enum  (Enter to choose · ◄► to cycle)".to_owned(),
                    FieldKind::Color => "color  (named tint or #RRGGBB · ◄► to cycle)".to_owned(),
                    FieldKind::Duration => "duration  (e.g. 530ms, 1s · ◄► to step)".to_owned(),
                    FieldKind::StringList => "list  (Enter to edit items)".to_owned(),
                    FieldKind::StringMap => "map  (Enter to edit key=value pairs)".to_owned(),
                    FieldKind::MountList => {
                        "mounts  (Enter to manage host → VM mounts and ro/rw mode)".to_owned()
                    },
                    FieldKind::KeyBinding => {
                        "shortcut  (Enter to capture · Backspace clear · Esc cancel)".to_owned()
                    },
                    _ => "text  (Enter to edit)".to_owned(),
                }
            };
            let mut out = vec![
                Line::from(vec![
                    Span::styled(
                        field.display_name,
                        Style::default().fg(p.text).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("  ({})", field.path), Style::default().fg(p.info)),
                    Span::styled(
                        format!("  ·  {constraint}"),
                        Style::default().fg(p.text_muted),
                    ),
                ]),
                Line::from(Span::styled(
                    field.description,
                    Style::default().fg(p.text_secondary),
                )),
            ];
            if let Some(err) = self.errors.get(field.path) {
                out.push(Line::from(Span::styled(
                    format!("✗ {err}"),
                    Style::default().fg(p.error).add_modifier(Modifier::BOLD),
                )));
            }
            out
        } else if let Some(action) = self.action_at_sel() {
            let mut out = vec![
                Line::from(vec![
                    Span::styled(
                        action.label,
                        Style::default().fg(p.text).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        "  ·  action  (Enter / Space to run)",
                        Style::default().fg(p.text_muted),
                    ),
                ]),
                Line::from(Span::styled(
                    action.description,
                    Style::default().fg(p.text_secondary),
                )),
            ];
            if let Some((msg, is_err)) = &self.action_status {
                out.push(Line::from(Span::styled(
                    msg.clone(),
                    Style::default()
                        .fg(if *is_err { p.error } else { p.accent })
                        .add_modifier(Modifier::BOLD),
                )));
            }
            out
        } else {
            vec![Line::from(Span::styled(
                "Select a setting to view details.",
                Style::default().fg(p.text_muted),
            ))]
        };

        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(p.border))
            .padding(Padding::horizontal(1))
            .title(Span::styled(" Details ", Style::default().fg(p.text_muted)));
        f.render_widget(
            Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
            area,
        );
    }

    fn render_enum_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let cur_val = self
            .field_at_sel()
            .map(|m| self.shown(m.path).0)
            .unwrap_or_default();
        let opts = self.enum_options();
        let items: Vec<ListItem> = opts
            .into_iter()
            .enumerate()
            .map(|(i, o)| {
                let active = o == cur_val;
                let selected = i == self.popup_sel;
                let line = Line::from(vec![
                    Span::styled(
                        if active { " ✓ " } else { "   " },
                        Style::default().fg(p.accent),
                    ),
                    Span::styled(
                        o,
                        Style::default()
                            .fg(if selected { p.text } else { p.text_secondary })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ]);
                ListItem::new(line)
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel));
        let popup = centered(area, 44, (items.len() as u16 + 2).min(18));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Select option (Enter · Esc) ",
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_color_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let mut names = self.color_options();
        let custom_idx = names.len();
        names.push("custom hex…".to_owned());
        let items: Vec<ListItem> = names
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let swatch = parse_swatch_color(&n, p.text_muted);
                let label_style = Style::default().fg(if i == self.popup_sel {
                    p.text
                } else {
                    p.text_secondary
                });
                if i == custom_idx && self.popup_sel == i {
                    let custom_swatch = parse_swatch_color(&self.buffer, p.text_muted);
                    ListItem::new(Line::from(vec![
                        Span::styled(" ██ ", Style::default().fg(custom_swatch)),
                        Span::styled(format!("{n}  "), label_style),
                        Span::styled(
                            format!("{}▌", self.buffer),
                            Style::default().fg(p.info).add_modifier(Modifier::BOLD),
                        ),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(" ██ ", Style::default().fg(swatch)),
                        Span::styled(n, label_style),
                    ]))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel));
        let popup = centered(area, 48, (items.len() as u16 + 2).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Color picker (Enter · Esc) ",
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_list_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let items: Vec<ListItem> = self
            .scratch
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {i:>2} │ "), Style::default().fg(p.accent)),
                        Span::styled(format!("{}▌", self.buffer), Style::default().fg(p.info)),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {i:>2} │ "), Style::default().fg(p.text_muted)),
                        Span::styled(
                            s.clone(),
                            Style::default().fg(if i == self.popup_sel {
                                p.text
                            } else {
                                p.text_secondary
                            }),
                        ),
                    ]))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 64, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " List — a add · d delete · Enter edit · Esc done ",
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_map_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let items: Vec<ListItem> = self
            .scratch_map
            .iter()
            .enumerate()
            .map(|(i, (k, v))| {
                if self.scratch_edit && i == self.popup_sel {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {k} = "), Style::default().fg(p.accent)),
                        Span::styled(format!("{}▌", self.buffer), Style::default().fg(p.info)),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {k}"), Style::default().fg(p.info)),
                        Span::styled(" = ", Style::default().fg(p.text_muted)),
                        Span::styled(
                            v.clone(),
                            Style::default().fg(if i == self.popup_sel {
                                p.text
                            } else {
                                p.text_secondary
                            }),
                        ),
                    ]))
                }
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 68, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Map — a add · d delete · Enter edit · Esc done ",
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_mount_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        let mut items: Vec<ListItem> = self
            .scratch_mounts
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let selected = i == self.popup_sel;
                if let Some(step) = self.mount_edit_step
                    && selected
                {
                    let (host_span, guest_span) = match step {
                        MountEditStep::Host => (
                            Span::styled(
                                format!("{}▌", self.buffer),
                                Style::default().fg(p.info).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(m.guest.clone(), Style::default().fg(p.text_muted)),
                        ),
                        MountEditStep::Guest => (
                            Span::styled(m.host.clone(), Style::default().fg(p.text)),
                            Span::styled(
                                format!("{}▌", self.buffer),
                                Style::default().fg(p.info).add_modifier(Modifier::BOLD),
                            ),
                        ),
                    };
                    ListItem::new(Line::from(vec![
                        Span::styled(" ", Style::default()),
                        host_span,
                        Span::styled("  →  ", Style::default().fg(p.accent)),
                        guest_span,
                        Span::styled(format!("  [{}]", m.mode), Style::default().fg(p.text_muted)),
                    ]))
                } else {
                    let mode_color = if m.mode == "rw" { p.warn } else { p.accent };
                    ListItem::new(Line::from(vec![
                        Span::styled(
                            format!(" {}", m.host),
                            Style::default().fg(if selected { p.text } else { p.text_secondary }),
                        ),
                        Span::styled("  →  ", Style::default().fg(p.text_muted)),
                        Span::styled(m.guest.clone(), Style::default().fg(p.info)),
                        Span::styled(
                            format!("  [{}]", m.mode),
                            Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
                        ),
                    ]))
                }
            })
            .collect();
        if items.is_empty() {
            items.push(ListItem::new(Line::from(Span::styled(
                " No mounts configured — press 'a' to add one.",
                Style::default().fg(p.text_muted),
            ))));
        }
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let title = match self.mount_edit_step {
            Some(MountEditStep::Host) => " Host path — Enter next · Esc cancel ",
            Some(MountEditStep::Guest) => " VM mount path — Enter save · Esc cancel ",
            None => " Mounts — a add · d del · m ro/rw · Enter edit · Esc done ",
        };
        let popup = centered(area, 76, (items.len() as u16 + 4).min(20));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            title,
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_font_popup(&self, f: &mut ratatui::Frame, area: Rect, p: &Palette) {
        if let Some(err) = &self.font_error {
            let popup = centered(area, 64, 8);
            f.render_widget(Clear, popup);
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(Span::styled(
                    " Fonts unavailable (Esc) ",
                    Style::default().fg(p.error).add_modifier(Modifier::BOLD),
                ))
                .border_style(Style::default().fg(p.error));
            f.render_widget(
                Paragraph::new(err.clone())
                    .style(Style::default().fg(p.text))
                    .block(block)
                    .wrap(Wrap { trim: false }),
                popup,
            );
            return;
        }

        let cur_val = self
            .field_at_sel()
            .map(|m| self.shown(m.path).0)
            .unwrap_or_default();
        let items: Vec<ListItem> = self
            .font_options
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let active = name.eq_ignore_ascii_case(&cur_val);
                let selected = i == self.popup_sel;
                let line = Line::from(vec![
                    Span::styled(
                        if active { " ✓ " } else { "   " },
                        Style::default().fg(p.accent),
                    ),
                    Span::styled(
                        name.clone(),
                        Style::default()
                            .fg(if selected { p.text } else { p.text_secondary })
                            .add_modifier(if selected {
                                Modifier::BOLD
                            } else {
                                Modifier::empty()
                            }),
                    ),
                ]);
                ListItem::new(line)
            })
            .collect();
        let mut state = ListState::default();
        state.select(Some(self.popup_sel.min(items.len().saturating_sub(1))));
        let popup = centered(area, 56, (items.len() as u16 + 2).min(22));
        f.render_widget(Clear, popup);
        f.render_stateful_widget(
            List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .title(Span::styled(
                            " Select monospace font (Enter · Esc) ",
                            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                        ))
                        .border_style(Style::default().fg(p.accent)),
                )
                .highlight_style(Style::default().bg(p.sel_bg)),
            popup,
            &mut state,
        );
    }

    fn render_theme_picker(&mut self, f: &mut ratatui::Frame, p: &Palette) {
        let target_path = self.field_at_sel().map(|m| m.path).unwrap_or("theme");
        let active_theme = self.effective_theme_name();
        render_theme_picker::<H>(
            f,
            target_path,
            &active_theme,
            &self.theme_query,
            &mut self.theme_sel,
            &mut self.theme_scroll,
            p,
        );
    }
}

fn is_font_family_path(path: &str) -> bool {
    path.starts_with("terminal.font_family.")
}

/// Picker choices use the literal string `"default"`; saving an unset
/// `Option<String>` writes YAML `null`, which loads back as an empty scalar.
fn is_font_default_edit(path: &str, value: &str) -> bool {
    is_font_family_path(path) && value.trim().eq_ignore_ascii_case("null")
}

fn file_font_value_is_default(value: &str) -> bool {
    let value = value.trim();
    value.is_empty() || value.eq_ignore_ascii_case("null") || value == "~"
}

fn edit_matches_file(path: &str, edit: &str, file: Option<&String>) -> bool {
    if is_font_default_edit(path, edit) {
        return file.is_none_or(|value| file_font_value_is_default(value));
    }
    file.is_some_and(|value| value == edit)
}

fn font_picker_options(fonts: &[String]) -> Vec<String> {
    let mut out = vec!["default".to_owned()];
    let mut seen = HashSet::from(["default".to_owned()]);
    let mut sorted: Vec<&str> = fonts
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    sorted.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    for name in sorted {
        if seen.insert(name.to_ascii_lowercase()) {
            out.push(name.to_owned());
        }
    }
    out
}

fn step_option(options: &[&str], current: &str, dir: i32) -> Option<String> {
    if options.is_empty() {
        return None;
    }
    let current = current.trim();
    let index = options
        .iter()
        .position(|option| option.eq_ignore_ascii_case(current));
    let next = match index {
        Some(index) => (index as i32 + dir).rem_euclid(options.len() as i32) as usize,
        None if dir < 0 => options.len() - 1,
        None => 0,
    };
    Some(options[next].to_owned())
}

fn font_edit_value(choice: &str) -> &str {
    if choice.eq_ignore_ascii_case("default") {
        "null"
    } else {
        choice
    }
}

/// Detects whether the hosting terminal / OS is currently in dark mode.
fn detect_system_is_dark() -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
        {
            return out.status.success()
                && String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .eq_ignore_ascii_case("dark");
        }
    }
    if let Ok(val) = env::var("NAVIX_SYSTEM_DARK") {
        let val = val.trim();
        if val == "1" || val.eq_ignore_ascii_case("true") || val.eq_ignore_ascii_case("dark") {
            return true;
        }
        if val == "0" || val.eq_ignore_ascii_case("false") || val.eq_ignore_ascii_case("light") {
            return false;
        }
    }
    true
}

/// Value shown for a row: the in-progress edit buffer when this row is being
/// edited, otherwise the stored value.
///
/// Kept as a pure helper so the editing display rule is unit-tested even
/// though the live renderer inlines it.
pub fn render_value(path: &str, stored: &str, editing: Option<(&str, &str)>) -> String {
    if let Some((edit_path, buf)) = editing
        && edit_path == path
    {
        return buf.to_owned();
    }
    format_display_value(path, stored)
}

/// Banner shown at startup when the config file exists but cannot be parsed.
/// `None` means "no banner" (missing file is fine — defaults apply).
pub fn startup_status(conf_path: &str) -> Option<String> {
    match fs::read_to_string(conf_path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("config unreadable ({e}); showing defaults")),
        Ok(raw) => {
            let parsed: Result<Value, _> = serde_saphyr::from_str(&raw);
            if parsed.is_err() {
                Some("config is corrupt; showing defaults — saving overwrites it".to_owned())
            } else {
                None
            }
        },
    }
}

#[cfg(test)]
mod key_capture_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use anyhow::Result;
    use crossterm::event::{KeyCode, KeyModifiers};
    use navix_schema::{FieldKind, FieldMeta};
    use tempfile::TempDir;

    use super::{App, Mode};
    use crate::{Host, ThemePreview};

    static SAVED_CALLS: AtomicUsize = AtomicUsize::new(0);

    struct TestHost;

    impl Host for TestHost {
        fn enum_variants(_type_name: &str) -> Option<&'static [&'static str]> {
            None
        }

        fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![("Quick Terminal", vec!["quick_terminal.shortcut"])]
        }

        fn theme_names() -> &'static [&'static str] {
            &[]
        }

        fn theme_preview(_name: &str) -> ThemePreview {
            ThemePreview::default()
        }

        fn validate_key_binding(input: &str) -> Result<String, String> {
            match input.trim() {
                "F12" | "Ctrl Shift KeyT" | "None" => Ok(input.trim().to_owned()),
                other => Err(format!("unsupported shortcut `{other}`")),
            }
        }

        fn on_config_saved(_conf_path: &str) -> Result<()> {
            SAVED_CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn app_for(dir: &TempDir) -> App<TestHost> {
        let path = dir.path().join("navix.yaml");
        let fields = [FieldMeta {
            path: "quick_terminal.shortcut",
            display_name: "Shortcut",
            description: "Global shortcut",
            kind: FieldKind::KeyBinding,
        }];
        App::<TestHost>::new(
            path.to_str().unwrap(),
            &fields,
            &[("Quick Terminal", vec!["quick_terminal.shortcut"])],
        )
    }

    #[test]
    fn key_binding_capture_accepts_and_cancels() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(&dir);
        app.start_edit();
        assert_eq!(app.mode, Mode::KeyBindingCapture);
        app.handle_key_capture(KeyCode::F(12), KeyModifiers::NONE);
        assert_eq!(app.mode, Mode::Browse);
        assert_eq!(
            app.edited
                .get("quick_terminal.shortcut")
                .map(String::as_str),
            Some("F12")
        );

        app.edited.clear();
        app.start_edit();
        app.handle_key_capture(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.mode, Mode::Browse);
        assert!(!app.edited.contains_key("quick_terminal.shortcut"));
    }

    #[test]
    fn key_binding_capture_clears_to_none_and_rejects_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(&dir);
        app.start_edit();
        app.handle_key_capture(KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(
            app.edited
                .get("quick_terminal.shortcut")
                .map(String::as_str),
            Some("None")
        );

        app.edited.clear();
        app.start_edit();
        app.handle_key_capture(
            KeyCode::Char('t'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        assert_eq!(
            app.edited
                .get("quick_terminal.shortcut")
                .map(String::as_str),
            Some("Ctrl Shift KeyT")
        );

        app.start_edit();
        app.handle_key_capture(KeyCode::Char('*'), KeyModifiers::NONE);
        assert_eq!(app.mode, Mode::KeyBindingCapture);
        assert!(app.errors.contains_key("quick_terminal.shortcut"));
    }

    #[test]
    fn config_save_invokes_host_hook() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(&dir);
        app.edited
            .insert("quick_terminal.shortcut".to_owned(), "F12".to_owned());
        let before = SAVED_CALLS.load(Ordering::SeqCst);
        app.do_save();
        assert_eq!(SAVED_CALLS.load(Ordering::SeqCst), before + 1);
    }
}

#[cfg(test)]
mod font_default_tests {
    use std::fs;

    use anyhow::Result;
    use navix_schema::{FieldKind, FieldMeta};
    use tempfile::TempDir;

    use super::{App, Mode};
    use crate::{Host, ThemePreview};

    const PATH: &str = "terminal.font_family.latin";

    struct FontHost;

    impl Host for FontHost {
        fn enum_variants(_type_name: &str) -> Option<&'static [&'static str]> {
            None
        }

        fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![("Terminal", vec![PATH])]
        }

        fn theme_names() -> &'static [&'static str] {
            &[]
        }

        fn theme_preview(_name: &str) -> ThemePreview {
            ThemePreview::default()
        }

        fn default_value(path: &str) -> Option<String> {
            (path == PATH).then(|| "default".to_owned())
        }

        fn on_config_saved(_conf_path: &str) -> Result<()> {
            Ok(())
        }

        fn monospace_fonts() -> Result<Vec<String>, String> {
            Ok(vec!["Menlo".to_owned()])
        }
    }

    struct ThemeHost;

    impl Host for ThemeHost {
        fn enum_variants(_type_name: &str) -> Option<&'static [&'static str]> {
            None
        }

        fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![("Theme", vec!["theme"])]
        }

        fn theme_names() -> &'static [&'static str] {
            &["One Dark Two", "Monokai CE Spectrum"]
        }

        fn theme_preview(_name: &str) -> ThemePreview {
            ThemePreview::default()
        }

        fn default_value(path: &str) -> Option<String> {
            (path == "theme").then(|| "Inherit".to_owned())
        }
    }

    #[test]
    fn resetting_saved_theme_restores_default_and_saves_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("navix.yaml");
        fs::write(
            &path,
            "version: \"1.0\"\nkind: Config\nspec:\n  theme: Monokai CE Spectrum\n",
        )
        .unwrap();
        let fields = [FieldMeta {
            path: "theme",
            display_name: "Theme",
            description: "Theme name or path, or Inherit to follow the OS theme",
            kind: FieldKind::Str {
                placeholder: "",
                secret: false,
            },
        }];
        let mut app =
            App::<ThemeHost>::new(path.to_str().unwrap(), &fields, &[("Theme", vec!["theme"])]);

        assert_eq!(app.shown("theme").0, "Monokai CE Spectrum");
        app.reset_field("theme");

        assert_eq!(app.shown("theme").0, "Inherit");
        assert!(app.is_dirty("theme"));

        app.do_save();

        assert_eq!(app.shown("theme").0, "Inherit");
        assert!(!app.is_dirty("theme"));
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("Monokai CE Spectrum"), "{raw}");
    }

    fn app_for(dir: &TempDir) -> App<FontHost> {
        let path = dir.path().join("navix.yaml");
        fs::write(
            &path,
            "version: \"1.0\"\nkind: Config\nspec:\n  terminal:\n    font_family:\n      latin: Menlo\n",
        )
        .unwrap();
        let fields = [FieldMeta {
            path: PATH,
            display_name: "Latin font",
            description: "Primary monospace font",
            kind: FieldKind::Str {
                placeholder: "",
                secret: false,
            },
        }];
        App::<FontHost>::new(path.to_str().unwrap(), &fields, &[("Terminal", vec![PATH])])
    }

    #[test]
    fn selecting_default_font_shows_default_and_saves_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(&dir);

        app.start_edit();
        assert_eq!(app.mode, Mode::FontPicker);
        app.popup_sel = 0;
        app.mode = Mode::Browse;
        app.edited.insert(
            PATH.to_owned(),
            super::font_edit_value("default").to_owned(),
        );

        assert_eq!(app.shown(PATH).0, "default");
        assert!(app.is_dirty(PATH));

        app.do_save();

        assert_eq!(app.shown(PATH).0, "default");
        assert!(!app.is_dirty(PATH));
        assert!(!app.edited.contains_key(PATH));
    }
}

#[cfg(test)]
mod palette_tests {
    use super::{font_edit_value, font_picker_options};

    #[test]
    fn test_font_picker_options_puts_default_first_and_dedups() {
        let options = font_picker_options(&[
            "Menlo".to_owned(),
            "Fira Code".to_owned(),
            "menlo".to_owned(),
            "default".to_owned(),
            " ".to_owned(),
        ]);
        assert_eq!(options, vec!["default", "Fira Code", "Menlo"]);
    }

    #[test]
    fn test_font_default_selection_routes_to_default() {
        assert_eq!(font_edit_value("default"), "null");
        assert_eq!(font_edit_value("Menlo"), "Menlo");
    }
}

#[cfg(test)]
mod theme_palette_tests {
    use std::fs;

    use navix_schema::FieldKind;
    use ratatui::style::Color;

    use super::{App, Host, ThemePreview};

    struct PaletteHost;

    impl Host for PaletteHost {
        fn enum_variants(_type_name: &str) -> Option<&'static [&'static str]> {
            None
        }

        fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![("Theme", vec!["theme"])]
        }

        fn theme_names() -> &'static [&'static str] {
            &["Dark Example", "Light Example"]
        }

        fn theme_preview(name: &str) -> ThemePreview {
            let (background, foreground) = if name == "Dark Example" {
                ([10, 10, 10], [240, 240, 240])
            } else {
                ([250, 250, 250], [20, 20, 20])
            };
            ThemePreview {
                background,
                foreground,
                selection_background: [80, 80, 80],
                selection_foreground: [250, 250, 250],
                cursor_background: [200, 200, 200],
                cursor_foreground: [10, 10, 10],
                normal: [[1, 2, 3]; 8],
                bright: [[4, 5, 6]; 8],
            }
        }

        fn adaptive_theme_name(dark_os: bool) -> &'static str {
            if dark_os {
                "Dark Example"
            } else {
                "Light Example"
            }
        }

        fn default_value(path: &str) -> Option<String> {
            (path == "theme").then(|| "Inherit".to_owned())
        }
    }

    #[test]
    fn settings_palette_tracks_theme_selection_and_inherit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("navix.yaml");
        fs::write(
            &path,
            "version: \"1.0\"\nkind: Config\nspec:\n  theme: Dark Example\n",
        )
        .unwrap();
        let fields = [navix_schema::FieldMeta {
            path: "theme",
            display_name: "Theme",
            description: "Theme name or path, or Inherit to follow the OS theme",
            kind: FieldKind::Str {
                placeholder: "",
                secret: false,
            },
        }];
        let mut app =
            App::<PaletteHost>::new(path.to_str().unwrap(), &fields, &[("Theme", vec!["theme"])]);
        assert_eq!(app.palette.text, Color::Rgb(240, 240, 240));

        app.set_edit("theme", "Light Example".to_owned());
        app.palette = app.compute_palette();
        assert_eq!(app.palette.text, Color::Rgb(20, 20, 20));

        app.reset_field("theme");
        app.system_is_dark = true;
        app.palette = app.compute_palette();
        assert_eq!(app.palette.text, Color::Rgb(240, 240, 240));
        app.system_is_dark = false;
        app.palette = app.compute_palette();
        assert_eq!(app.palette.text, Color::Rgb(20, 20, 20));
    }
}

#[cfg(test)]
mod stepping_tests {
    use navix_schema::{FieldKind, FieldMeta};

    use super::{App, Mode};
    use crate::{Host, ThemePreview};

    struct StepHost;

    impl Host for StepHost {
        fn enum_variants(name: &str) -> Option<&'static [&'static str]> {
            match name {
                "CursorShape" => Some(&["block", "beam", "underline"]),
                "Tint" => Some(&["black", "red", "foreground"]),
                _ => None,
            }
        }

        fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
            vec![(
                "Test",
                vec![
                    "enum_field",
                    "color_field",
                    "bool_field",
                    "float_field",
                    "int_field",
                    "duration_field",
                ],
            )]
        }

        fn theme_names() -> &'static [&'static str] {
            &[]
        }

        fn theme_preview(_name: &str) -> ThemePreview {
            ThemePreview::default()
        }

        fn default_value(path: &str) -> Option<String> {
            Some(
                match path {
                    "enum_field" => "beam",
                    "color_field" => "foreground",
                    "bool_field" => "false",
                    "float_field" => "1.0",
                    "int_field" => "10",
                    "duration_field" => "530ms",
                    _ => return None,
                }
                .to_owned(),
            )
        }
    }

    fn app_for(dir: &tempfile::TempDir) -> App<StepHost> {
        let path = dir.path().join("navix.yaml");
        let fields = [
            FieldMeta {
                path: "enum_field",
                display_name: "Enum",
                description: "Enum field",
                kind: FieldKind::Enum {
                    type_name: "CursorShape",
                },
            },
            FieldMeta {
                path: "color_field",
                display_name: "Color",
                description: "Color field",
                kind: FieldKind::Color,
            },
            FieldMeta {
                path: "bool_field",
                display_name: "Bool",
                description: "Bool field",
                kind: FieldKind::Bool,
            },
            FieldMeta {
                path: "float_field",
                display_name: "Float",
                description: "Float field",
                kind: FieldKind::Float {
                    min: Some(0.5),
                    max: Some(3.0),
                },
            },
            FieldMeta {
                path: "int_field",
                display_name: "Int",
                description: "Int field",
                kind: FieldKind::Int {
                    min: Some(0),
                    max: Some(20),
                },
            },
            FieldMeta {
                path: "duration_field",
                display_name: "Duration",
                description: "Duration field",
                kind: FieldKind::Duration,
            },
        ];
        App::<StepHost>::new(
            path.to_str().unwrap(),
            &fields,
            &[(
                "Test",
                vec![
                    "enum_field",
                    "color_field",
                    "bool_field",
                    "float_field",
                    "int_field",
                    "duration_field",
                ],
            )],
        )
    }

    #[test]
    fn arrows_step_enums_colors_booleans_numbers_and_durations() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_for(&dir);
        assert_eq!(app.mode, Mode::Browse);

        app.sel = 0;
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("enum_field").map(String::as_str),
            Some("underline")
        );
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("enum_field").map(String::as_str),
            Some("block")
        );
        app.step_numeric(-1);
        assert_eq!(
            app.edited.get("enum_field").map(String::as_str),
            Some("underline")
        );

        app.sel = 1;
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("color_field").map(String::as_str),
            Some("black")
        );
        app.step_numeric(-1);
        assert_eq!(
            app.edited.get("color_field").map(String::as_str),
            Some("foreground")
        );

        app.sel = 2;
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("bool_field").map(String::as_str),
            Some("true")
        );

        app.sel = 3;
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("float_field").map(String::as_str),
            Some("1.1")
        );

        app.sel = 4;
        app.step_numeric(1);
        assert_eq!(app.edited.get("int_field").map(String::as_str), Some("11"));

        app.sel = 5;
        app.step_numeric(1);
        assert_eq!(
            app.edited.get("duration_field").map(String::as_str),
            Some("540ms")
        );
        app.step_numeric(-1);
        assert_eq!(
            app.edited.get("duration_field").map(String::as_str),
            Some("530ms")
        );

        app.do_save();
        assert!(app.errors.is_empty(), "{:?}", app.errors);
    }
}

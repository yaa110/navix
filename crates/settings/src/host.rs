//! Host-provided lookups for the settings TUI.
//!
//! The editor is generic over the schema (`ConfigMeta`) but must not depend
//! on the host application's manifest, so everything it cannot own — the enum
//! option registry, the sidebar categories, and the theme list/preview — is
//! supplied through [`Host`].

use std::collections::BTreeMap;

use anyhow::Result;

/// A non-persisted action button displayed inside a settings category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryAction {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

/// Result returned by [`Host::run_action`], including a user-facing status
/// message and optional config field overrides applied by the action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionOutcome {
    pub message: String,
    pub updated_fields: Vec<(String, String)>,
}

impl ActionOutcome {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            updated_fields: Vec::new(),
        }
    }

    pub fn with_field(mut self, path: impl Into<String>, value: impl Into<String>) -> Self {
        self.updated_fields.push((path.into(), value.into()));
        self
    }
}

/// Colors a theme exposes to the preview pane, as 0–255 RGB triples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThemePreview {
    pub background: [u8; 3],
    pub foreground: [u8; 3],
    pub selection_background: [u8; 3],
    pub selection_foreground: [u8; 3],
    pub cursor_background: [u8; 3],
    pub cursor_foreground: [u8; 3],
    /// Normal-intensity palette: black, red, green, yellow, blue, magenta,
    /// cyan, white.
    pub normal: [[u8; 3]; 8],
    /// Bright-intensity palette, in the same order as [`Self::normal`].
    pub bright: [[u8; 3]; 8],
}

/// One shortcut binding entry for the interactive keymap editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapEntry {
    /// Kebab-case action identifier written to `keymap.yaml` (e.g. `"tab-new"`).
    pub action_id: String,
    /// Human-readable action name (e.g. `"Tab New"`).
    pub label: String,
    /// Category name (e.g. `"Tabs"`, `"Panes"`, `"Terminal"`).
    pub category: String,
    /// Sort rank of the category.
    pub category_rank: u8,
    /// Active key binding in config syntax (e.g. `"Cmd KeyT"`), or `""` when unbound.
    pub binding: String,
    /// Built-in default binding for the current mapping mode.
    pub default_binding: String,
}

/// Loaded keymap state for the interactive keymap editor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeymapData {
    /// `"direct"`, `"prefix"`, or `"none"`.
    pub mapping: String,
    /// Whether unspecified actions inherit built-in defaults.
    pub inherit: bool,
    /// Prefix key in config syntax (e.g. `"Ctrl KeyB"`).
    pub prefix_key: String,
    /// Resolved keymap YAML path (empty if using built-in defaults).
    pub file_path: String,
    /// All editable actions sorted by `(category_rank, label)`.
    pub entries: Vec<KeymapEntry>,
}

/// Application data the settings editor reads but does not own.
pub trait Host {
    /// Option list for a named enum type (`None` when the type is unknown).
    fn enum_variants(type_name: &str) -> Option<&'static [&'static str]>;

    /// Sidebar categories as `(title, dotted field paths)`.
    fn categories() -> Vec<(&'static str, Vec<&'static str>)>;

    /// Built-in theme names, in display order.
    fn theme_names() -> &'static [&'static str];

    /// Preview colors for `name`; hosts fall back to their default theme
    /// when the name is unknown.
    fn theme_preview(name: &str) -> ThemePreview;

    /// Built-in default theme name for an OS dark/light state, used to resolve
    /// the adaptive `Inherit` theme setting.
    fn adaptive_theme_name(dark_os: bool) -> &'static str {
        if dark_os {
            Self::theme_names().first().copied().unwrap_or("")
        } else {
            Self::theme_names().last().copied().unwrap_or("")
        }
    }

    /// Built-in default value for a dotted config path, shown when the field is
    /// unset (or points to a legacy bundled default path).
    fn default_value(_path: &str) -> Option<String> {
        None
    }

    /// Validates and canonicalizes a config-syntax keyboard shortcut.
    fn validate_key_binding(input: &str) -> Result<String, String> {
        Ok(input.trim().to_owned())
    }

    /// Called after the settings editor persists the config file.
    fn on_config_saved(_conf_path: &str) -> Result<()> {
        Ok(())
    }

    /// Returns monospace font family names installed on the system.
    ///
    /// The error string is shown verbatim in the picker when loading fails.
    fn monospace_fonts() -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// Loads the active keymap (or built-in defaults) for the keymap editor.
    /// When `mapping_override` is `Some`, recomputes default bindings for that
    /// mode (`"direct"`, `"prefix"`, or `"none"`).
    fn load_keymap(
        _conf_path: &str,
        _keymap_path: Option<&str>,
        _mapping_override: Option<&str>,
    ) -> KeymapData {
        KeymapData::default()
    }

    /// Persists keymap edits to disk and returns the keymap file path to store
    /// in `config.yaml` (under `spec.keymap`).
    fn save_keymap(
        _conf_path: &str,
        _keymap_path: Option<&str>,
        _data: &KeymapData,
    ) -> Result<String> {
        anyhow::bail!("keymap editing is not supported by this host")
    }

    /// Whether a field should currently be visible given the active values.
    fn is_field_visible(_path: &str, _values: &BTreeMap<String, String>) -> bool {
        true
    }

    /// Whether a category action button should currently be visible given the active values.
    fn is_action_visible(_action_id: &str, _values: &BTreeMap<String, String>) -> bool {
        true
    }

    /// Optional suffix displayed next to a field's value (e.g. `(Downloaded 26.04)`).
    fn value_annotation(
        _path: &str,
        _value: &str,
        _values: &BTreeMap<String, String>,
    ) -> Option<String> {
        None
    }

    /// Optional contextual guidance displayed in the Details panel for a field.
    fn field_guide(
        _path: &str,
        _value: &str,
        _values: &BTreeMap<String, String>,
    ) -> Option<String> {
        None
    }

    /// Optional dynamic integer bounds `(min, max)` overriding static schema
    /// bounds (for host-dependent limits such as available CPU cores or RAM).
    fn int_bounds(_path: &str) -> Option<(i128, i128)> {
        None
    }

    /// Optional step increment used when stepping an integer field with `◄►`.
    fn int_step(_path: &str) -> Option<i128> {
        None
    }

    /// Non-persisted action buttons shown inside `category`.
    fn category_actions(_category: &str) -> Vec<CategoryAction> {
        Vec::new()
    }

    /// Executes a non-persisted category action and returns an [`ActionOutcome`].
    fn run_action(
        _action_id: &str,
        _conf_path: &str,
        _values: &BTreeMap<String, String>,
    ) -> Result<ActionOutcome> {
        anyhow::bail!("action is not supported by this host")
    }
}

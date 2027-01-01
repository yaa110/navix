//! Runtime schema types for the settings TUI.
//!
//! Split from `navix-macros` because proc-macro crates cannot export
//! runtime items. The `ConfigMeta` derive in `navix-macros` generates
//! `impl ::navix_schema::ConfigMeta` blocks referring to these types.

/// One settings field in dotted-path form (e.g. `terminal.font_size`).
#[derive(Clone, Debug)]
pub struct FieldMeta {
    pub path: &'static str,
    pub display_name: &'static str,
    pub description: &'static str,
    pub kind: FieldKind,
}

/// Widget hint for the settings TUI.
#[derive(Clone, Debug)]
pub enum FieldKind {
    Bool,
    Int {
        min: Option<i128>,
        max: Option<i128>,
    },
    Float {
        min: Option<f64>,
        max: Option<f64>,
    },
    Str {
        placeholder: &'static str,
        secret: bool,
    },
    /// Single-select; options come from [`EnumMeta::VARIANTS`] of the named type.
    Enum {
        type_name: &'static str,
    },
    Duration,
    Color,
    StringList,
    StringMap,
    /// Structured list of host-to-guest mount entries (`host`, `guest`, `mode`).
    MountList,
    /// Config-syntax keyboard shortcut (`F12`, `Cmd Shift Space`, `None`).
    KeyBinding,
    Nested(&'static str),
}

/// A settings sidebar category.
#[derive(Clone, Debug)]
pub struct CategoryMeta {
    pub title: &'static str,
    pub fields: &'static [&'static str],
}

/// Schema reflection for the settings TUI.
pub trait ConfigMeta {
    fn fields() -> Vec<FieldMeta>;
    fn categories() -> Vec<CategoryMeta> {
        Vec::new()
    }
}

/// Option list for a single-select settings enum.
///
/// Derived with `#[derive(ConfigMeta)]` on fieldless enums; variant names
/// follow `#[serde(rename_all = "lowercase")]` when present so they match
/// the YAML values users write.
pub trait EnumMeta {
    const VARIANTS: &'static [&'static str];
}

#[doc(hidden)]
pub mod __private {
    /// Joins a nested path prefix at runtime (`terminal` + `font_size`).
    /// Leaks once per schema build; the schema lives for the process lifetime.
    pub fn join_path(prefix: &'static str, suffix: &'static str) -> &'static str {
        Box::leak(format!("{prefix}.{suffix}").into_boxed_str())
    }
}

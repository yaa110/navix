use navix_schema::FieldKind;

use crate::{
    Host, ThemePreview,
    validate::{validate_pending_edit, validate_scalar},
};

/// Minimal host for validator tests: only the enum registry matters here.
struct TestHost;

impl Host for TestHost {
    fn enum_variants(type_name: &str) -> Option<&'static [&'static str]> {
        Some(match type_name {
            "TestMode" => &["a", "b"],
            "Tint" => &["red", "green", "blue"],
            _ => return None,
        })
    }

    fn categories() -> Vec<(&'static str, Vec<&'static str>)> {
        Vec::new()
    }

    fn theme_names() -> &'static [&'static str] {
        &[]
    }

    fn theme_preview(_name: &str) -> ThemePreview {
        ThemePreview::default()
    }
}

#[test]
fn test_validate_int_float_bounds() {
    let int = FieldKind::Int {
        min: Some(1),
        max: Some(100),
    };
    assert!(validate_scalar::<TestHost>(&int, "16").is_ok());
    assert!(validate_scalar::<TestHost>(&int, "0").is_err());
    assert!(validate_scalar::<TestHost>(&int, "abc").is_err());
    let float = FieldKind::Float {
        min: Some(6.0),
        max: Some(72.0),
    };
    assert!(validate_scalar::<TestHost>(&float, "14.0").is_ok());
    assert!(validate_scalar::<TestHost>(&float, "200").is_err());
}

#[test]
fn test_validate_duration_and_bool() {
    assert!(validate_scalar::<TestHost>(&FieldKind::Duration, "530ms").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Duration, "1s").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Duration, "soon").is_err());
    assert!(validate_scalar::<TestHost>(&FieldKind::Bool, "true").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Bool, "yes").is_err());
}

#[test]
fn test_validate_pending_edit_accepts_enum_variants() {
    // Regression: enum edits must be saveable. `validate_scalar` rejects
    // `Enum` (widget-only), so the save path needs the registry check.
    let kind = FieldKind::Enum {
        type_name: "TestMode",
    };
    assert_eq!(validate_pending_edit::<TestHost>(&kind, "a").unwrap(), "a");
    assert!(validate_pending_edit::<TestHost>(&kind, "neon").is_err());
    // Scalars keep working through the same entry point.
    let float = FieldKind::Float {
        min: Some(6.0),
        max: Some(72.0),
    };
    assert!(validate_pending_edit::<TestHost>(&float, "14.0").is_ok());
    assert!(validate_pending_edit::<TestHost>(&float, "200").is_err());
}

#[test]
fn test_validate_pending_edit_rejects_enum_type_missing_from_host() {
    // The registry comes from the host; an unknown type must not silently pass.
    let kind = FieldKind::Enum {
        type_name: "NoSuchEnum",
    };
    let err = validate_pending_edit::<TestHost>(&kind, "dark").unwrap_err();
    assert!(err.contains("NoSuchEnum"), "{err}");
}

#[test]
fn test_validate_color_and_free_text() {
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "red").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "#ff0000").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "#ff0000ff").is_ok());
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "not a color!").is_err());
    let str_kind = FieldKind::Str {
        placeholder: "",
        secret: false,
    };
    assert!(validate_scalar::<TestHost>(&str_kind, "anything goes").is_ok());
}

#[test]
fn test_validate_color_uses_host_tint_registry() {
    // A tint name the host does not know must be rejected even though it
    // looks like a word rather than a hex color.
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "chartreuse").is_err());
    assert!(validate_scalar::<TestHost>(&FieldKind::Color, "blue").is_ok());
}

#[test]
fn mount_list_validation_canonicalizes_and_rejects_bad_entries() {
    let kind = FieldKind::MountList;
    let canonical =
        validate_scalar::<TestHost>(&kind, "- host: ~/code\n  guest: /mnt/code/\n  mode: rw\n")
            .unwrap();
    assert_eq!(
        canonical,
        r#"[{"guest":"/mnt/code","host":"~/code","mode":"rw"}]"#
    );
    assert!(validate_scalar::<TestHost>(&kind, "{}").is_err());
    assert!(validate_scalar::<TestHost>(&kind, "- host: ~/code\n").is_err());
    assert!(validate_scalar::<TestHost>(&kind, "- host: ~/code\n  guest: relative\n").is_err());
    assert!(validate_scalar::<TestHost>(&kind, "- host: ~/code\n  guest: /mnt/../etc\n").is_err());
    assert!(
        validate_scalar::<TestHost>(&kind, "- host: ~/code\n  guest: /mnt/code\n  mode: bad\n")
            .is_err()
    );
}

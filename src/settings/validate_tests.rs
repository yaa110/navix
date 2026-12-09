use zepix_schema::FieldKind;

use crate::settings::validate::{validate_pending_edit, validate_scalar};

#[test]
fn test_validate_int_float_bounds() {
    let int = FieldKind::Int {
        min: Some(1),
        max: Some(100),
    };
    assert!(validate_scalar(&int, "16").is_ok());
    assert!(validate_scalar(&int, "0").is_err());
    assert!(validate_scalar(&int, "abc").is_err());
    let float = FieldKind::Float {
        min: Some(6.0),
        max: Some(72.0),
    };
    assert!(validate_scalar(&float, "14.0").is_ok());
    assert!(validate_scalar(&float, "200").is_err());
}

#[test]
fn test_validate_duration_and_bool() {
    assert!(validate_scalar(&FieldKind::Duration, "530ms").is_ok());
    assert!(validate_scalar(&FieldKind::Duration, "1s").is_ok());
    assert!(validate_scalar(&FieldKind::Duration, "soon").is_err());
    assert!(validate_scalar(&FieldKind::Bool, "true").is_ok());
    assert!(validate_scalar(&FieldKind::Bool, "yes").is_err());
}

#[test]
fn test_validate_pending_edit_accepts_enum_variants() {
    // Regression: enum edits must be saveable. `validate_scalar` rejects
    // `Enum` (widget-only), so the save path needs the registry check.
    let kind = FieldKind::Enum {
        type_name: "Appearance",
    };
    assert_eq!(validate_pending_edit(&kind, "dark").unwrap(), "dark");
    assert!(validate_pending_edit(&kind, "neon").is_err());
    // Scalars keep working through the same entry point.
    let float = FieldKind::Float {
        min: Some(6.0),
        max: Some(72.0),
    };
    assert!(validate_pending_edit(&float, "14.0").is_ok());
    assert!(validate_pending_edit(&float, "200").is_err());
}

#[test]
fn test_validate_color_and_free_text() {
    assert!(validate_scalar(&FieldKind::Color, "red").is_ok());
    assert!(validate_scalar(&FieldKind::Color, "#ff0000").is_ok());
    assert!(validate_scalar(&FieldKind::Color, "#ff0000ff").is_ok());
    assert!(validate_scalar(&FieldKind::Color, "not a color!!").is_err());
    let str_kind = FieldKind::Str {
        placeholder: "",
        secret: false,
    };
    assert!(validate_scalar(&str_kind, "anything goes").is_ok());
}

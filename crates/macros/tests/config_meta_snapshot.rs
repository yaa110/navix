use zepix_macros::ConfigMeta;
use zepix_schema::{ConfigMeta as _, FieldKind};

#[derive(ConfigMeta)]
#[allow(dead_code)]
struct Terminal {
    #[config(display_name = "Font size", description = "Base font size in logical pixels")]
    font_size: f32,
    #[config(display_name = "Scrollback size", description = "Size of scrollback buffer in bytes")]
    scrollback_size: u64,
}

#[derive(ConfigMeta)]
#[allow(dead_code)]
struct TestConfig {
    #[config(display_name = "Appearance", description = "System-wide appearance mode")]
    appearance: String,
    #[config(display_name = "Terminal", description = "Terminal related configs")]
    terminal: Terminal,
}

#[test]
fn test_config_meta_snapshot_has_expected_paths() {
    let fields = TestConfig::fields();
    let paths: Vec<&str> = fields.iter().map(|f| f.path).collect();
    assert!(paths.contains(&"appearance"), "missing appearance in {paths:?}");
    assert!(
        paths.contains(&"terminal.font_size"),
        "missing terminal.font_size in {paths:?}"
    );
    let font = fields.iter().find(|f| f.path == "terminal.font_size").unwrap();
    assert_eq!(font.display_name, "Font size");
    assert!(
        matches!(font.kind, FieldKind::Float { .. }),
        "unexpected kind for font_size"
    );
}

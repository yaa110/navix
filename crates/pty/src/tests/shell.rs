use crate::ShellIntegration;

#[test]
fn test_environment() {
    let env = ShellIntegration::environment("test-term", "1.0");
    assert!(
        env.iter()
            .any(|(k, v)| k == "TERM_PROGRAM" && v == "test-term")
    );
    assert!(
        env.iter()
            .any(|(k, v)| k == "TERM_PROGRAM_VERSION" && v == "1.0")
    );
    let features = env
        .iter()
        .find(|(k, _)| k == "NAVIX_SHELL_FEATURES")
        .map(|(_, v)| v.as_str())
        .unwrap_or_default();
    assert!(
        !features
            .split(',')
            .any(|feature| feature.starts_with("cursor"))
    );
}

#[test]
fn test_integration_scripts_do_not_override_cursor_shape() {
    for (name, script) in [
        ("bash", ShellIntegration::bash_integration_script()),
        ("zsh", ShellIntegration::zsh_integration_script()),
        ("fish", ShellIntegration::fish_integration_script()),
    ] {
        assert!(
            !script.contains("cursor"),
            "{name} integration must not override the configured cursor shape"
        );
    }
}

#[test]
fn test_scripts_not_empty() {
    assert!(!ShellIntegration::ash_integration_script().is_empty());
    assert!(!ShellIntegration::bash_integration_script().is_empty());
    assert!(!ShellIntegration::zsh_integration_script().is_empty());
    assert!(!ShellIntegration::fish_integration_script().is_empty());
    assert!(!ShellIntegration::nushell_integration_script().is_empty());
    assert!(!ShellIntegration::posix_integration_script().is_empty());
}

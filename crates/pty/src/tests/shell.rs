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
    assert!(env.iter().any(|(k, _)| k == "NAVIX_SHELL_FEATURES"));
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

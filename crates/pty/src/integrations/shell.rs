use crate::{
    EventLoop, PtyId, Result,
    integrations::{bash, fish, nushell, posix, zsh},
};

/// Provides shell integration scripts and environment configuration.
pub struct ShellIntegration;

impl ShellIntegration {
    /// Generates environment variables for shell integration.
    pub fn environment(term_program: &str, term_version: &str) -> Vec<(String, String)> {
        vec![
            ("COLORTERM".into(), "truecolor".into()),
            ("TERM".into(), "xterm-256color".into()),
            ("TERM_PROGRAM".into(), term_program.into()),
            ("TERM_PROGRAM_VERSION".into(), term_version.into()),
            (
                "ZEPIX_SHELL_FEATURES".into(),
                "cursor,sudo,ssh-env,path,title".into(),
            ),
        ]
    }

    /// Returns Nushell integration script.
    pub fn nushell_integration_script() -> &'static str {
        nushell::SCRIPT
    }

    /// Returns Bash integration script.
    pub fn bash_integration_script() -> &'static str {
        bash::SCRIPT
    }

    /// Returns Zsh integration script.
    pub fn zsh_integration_script() -> &'static str {
        zsh::SCRIPT
    }

    /// Returns Fish integration script.
    pub fn fish_integration_script() -> &'static str {
        fish::SCRIPT
    }

    /// Returns POSIX shell integration script.
    pub fn posix_integration_script() -> &'static str {
        posix::SCRIPT
    }

    /// Returns Ash integration script.
    ///
    /// Ash is POSIX-compatible; reuse the POSIX integration script.
    pub fn ash_integration_script() -> &'static str {
        posix::SCRIPT
    }

    /// Injects an initial payload into PTY after creation to clear the screen.
    pub fn inject_clear_screen(event_loop: &mut EventLoop, pty_id: PtyId) -> Result<()> {
        let payload = b"\x1b[2J\x1b[H";
        event_loop.write(pty_id, payload)?;
        Ok(())
    }
}

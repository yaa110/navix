use crate::integrations::bash;
use crate::integrations::fish;
use crate::integrations::posix;
use crate::integrations::zsh;
use crate::{EventLoop, PtyId, Result};

pub struct ShellIntegration;

impl ShellIntegration {
    pub fn environment(term_program: &str, term_version: &str) -> Vec<(String, String)> {
        vec![
            ("COLORTERM".into(), "truecolor".into()),
            ("TERM".into(), "xterm-256color".into()),
            ("TERM_PROGRAM".into(), term_program.into()),
            ("TERM_PROGRAM_VERSION".into(), term_version.into()),
            (
                "NAVIX_SHELL_FEATURES".into(),
                "cursor,sudo,ssh-env,path,title".into(),
            ),
        ]
    }

    pub fn bash_integration_script() -> &'static str {
        bash::SCRIPT
    }

    pub fn zsh_integration_script() -> &'static str {
        zsh::SCRIPT
    }

    pub fn fish_integration_script() -> &'static str {
        fish::SCRIPT
    }

    pub fn posix_integration_script() -> &'static str {
        posix::SCRIPT
    }

    pub fn inject_post_creation_payload(event_loop: &mut EventLoop, pty_id: PtyId) -> Result<()> {
        let payload = b"\x1b[2J\x1b[H";
        event_loop.write(pty_id, payload)?;
        Ok(())
    }
}

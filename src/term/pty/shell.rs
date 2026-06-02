use std::{collections::HashMap, ffi::CStr, path::Path};

use rustc_hash::FxHashSet;
use zepix_pty::ShellIntegration;

use crate::manifest::ShellIntegrationName;

#[derive(Debug)]
pub struct Shell {
    pub command: String,
    pub args: Vec<String>,
    pub envs: Vec<(String, String)>,
    pub login: bool,
    pub integration: &'static str,
}

impl Shell {
    /// Cretaes a new instance of [`Shell`].
    pub fn new(
        command: &str,
        args: &[String],
        envs: &HashMap<String, String>,
        login: bool,
        integration: ShellIntegrationName,
    ) -> anyhow::Result<Self> {
        if !Path::new(&command).exists() {
            return Err(anyhow::anyhow!("command not found: {command}"));
        }

        Ok(Self {
            command: command.into(),
            args: args.to_vec(),
            envs: Self::env(envs),
            login,
            integration: match integration {
                ShellIntegrationName::Bash => ShellIntegration::bash_integration_script(),
                ShellIntegrationName::Fish => ShellIntegration::fish_integration_script(),
                ShellIntegrationName::Nushell => ShellIntegration::nushell_integration_script(),
                ShellIntegrationName::Zsh => ShellIntegration::zsh_integration_script(),
                ShellIntegrationName::Posix => ShellIntegration::posix_integration_script(),
                ShellIntegrationName::None => "",
            },
        })
    }

    /// Detects the default user shell deterministically.
    ///
    /// Resolution order:
    /// 1. `$SHELL` environment variable (if path exists)
    /// 2. `getpwuid(getuid())->pw_shell` from `/etc/passwd`
    /// 3. `"/bin/sh"` fallback
    fn detect_shell() -> String {
        if let Ok(shell) = std::env::var("SHELL")
            && !shell.is_empty()
            && Path::new(&shell).exists()
        {
            return shell;
        }

        let uid = unsafe { libc::getuid() };
        let pwd = unsafe { libc::getpwuid(uid) };
        if !pwd.is_null() && !unsafe { *pwd }.pw_shell.is_null() {
            let shell_ptr = unsafe { *pwd }.pw_shell;
            let c_str = unsafe { CStr::from_ptr(shell_ptr) };
            if let Ok(s) = c_str.to_str()
                && !s.is_empty()
                && Path::new(s).exists()
            {
                return s.to_owned();
            }
        }

        "/bin/sh".to_owned()
    }

    fn detect_integration(shell_path: &str) -> &'static str {
        let name = Path::new(shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh");
        match name {
            "bash" => ShellIntegration::bash_integration_script(),
            "fish" => ShellIntegration::fish_integration_script(),
            "nushell" => ShellIntegration::nushell_integration_script(),
            "zsh" => ShellIntegration::zsh_integration_script(),
            _ => ShellIntegration::posix_integration_script(),
        }
    }

    /// Builds the full environment variable list for a new PTY process.
    ///
    /// Includes:
    /// - Protected environment variables from [`ShellIntegration::environment`].
    /// - User-defined environment variables.
    fn env(envs: &HashMap<String, String>) -> Vec<(String, String)> {
        let mut env = Vec::new();
        let mut protected = FxHashSet::default();

        for (key, val) in
            ShellIntegration::environment(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
                .into_iter()
        {
            protected.insert(key.clone());
            env.push((key, val));
        }

        for (key, val) in envs.iter().filter(|(k, _)| !protected.contains(*k)) {
            env.push((key.clone(), val.clone()));
        }

        env
    }
}

impl Default for Shell {
    fn default() -> Self {
        let shell_path = Self::detect_shell();
        Self {
            integration: Self::detect_integration(shell_path.as_str()),
            command: shell_path,
            args: Vec::new(),
            envs: Self::env(&HashMap::new()),
            login: true,
        }
    }
}

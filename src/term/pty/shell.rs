use std::{
    collections::HashMap,
    ffi::CStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use rustc_hash::FxHashSet;
use zepix_pty::ShellIntegration;

use crate::manifest::ShellIntegrationName;

#[derive(Debug)]
pub struct Shell {
    pub command: String,
    pub args: Vec<String>,
    pub envs: Vec<(String, String)>,
    pub login: bool,
    /// Shell name ("bash", "zsh", "fish", etc.) used for integration setup.
    pub shell_name: String,
}

impl Shell {
    /// Creates a new instance of [`Shell`].
    pub fn new(
        command: &str,
        args: &[String],
        envs: &HashMap<String, String>,
        login: bool,
        integration: ShellIntegrationName,
    ) -> anyhow::Result<Self> {
        let command_exists = if command.contains('/') {
            Path::new(&command).exists()
        } else {
            std::env::var("PATH")
                .unwrap_or_default()
                .split(':')
                .any(|dir| Path::new(dir).join(command).is_file())
        };
        if !command_exists {
            return Err(anyhow::anyhow!("command not found: {command}"));
        }

        let shell_name = Path::new(command)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh")
            .to_owned();

        let script = match integration {
            ShellIntegrationName::Ash => ShellIntegration::ash_integration_script(),
            ShellIntegrationName::Bash => ShellIntegration::bash_integration_script(),
            ShellIntegrationName::Fish => ShellIntegration::fish_integration_script(),
            ShellIntegrationName::Nushell => ShellIntegration::nushell_integration_script(),
            ShellIntegrationName::Posix => ShellIntegration::posix_integration_script(),
            ShellIntegrationName::Zsh => ShellIntegration::zsh_integration_script(),
            ShellIntegrationName::None => "",
        };

        let mut env = Self::base_env(envs);
        if !script.is_empty() {
            Self::inject_integration_env(&shell_name, script, &mut env);
        }

        // Bash only sources BASH_ENV for non-interactive shells. For interactive
        // sessions, load the integration script via --rcfile instead.
        let mut args = args.to_vec();
        if shell_name == "bash"
            && !script.is_empty()
            && let Some((_, path)) = env.iter().find(|(k, _)| k == "BASH_ENV")
        {
            args.push("--rcfile".into());
            args.push(path.clone());
        }

        Ok(Self {
            command: command.into(),
            args,
            envs: env,
            login,
            shell_name,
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

    fn detect_integration_script(shell_path: &str) -> &'static str {
        let name = Path::new(shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh");
        match name {
            "ash" | "dash" | "sh" => ShellIntegration::posix_integration_script(),
            "bash" => ShellIntegration::bash_integration_script(),
            "fish" => ShellIntegration::fish_integration_script(),
            "nushell" | "nu" => ShellIntegration::nushell_integration_script(),
            "zsh" => ShellIntegration::zsh_integration_script(),
            _ => ShellIntegration::posix_integration_script(),
        }
    }

    /// Writes the integration script to a temp file and adds the appropriate
    /// environment variable so the shell sources it during startup — before
    /// the interactive prompt is shown.
    ///
    /// - **bash**: `BASH_ENV` points to the script file. Bash sources this
    ///   for every non-interactive shell too, but the script guards itself
    ///   with `[[ "$-" != *i* ]]`.
    /// - **zsh**: `ZDOTDIR` points to a temp directory containing `.zshrc`.
    ///   Zsh sources `$ZDOTDIR/.zshrc` instead of `~/.zshrc`, so we write a
    ///   stub that sources the real `~/.zshrc` first, then the integration.
    /// - **fish / others**: `ZEPIX_INTEGRATION_SCRIPT` is set so that
    ///   fish's config.fish can pick it up via `source $ZEPIX_INTEGRATION_SCRIPT`.
    ///   For POSIX shells, POSIX sh sources `ENV` if set.
    fn integration_suffix() -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        format!("{pid}_{seq}_{nanos}")
    }

    fn write_integration_file(path: &Path, content: &str) -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all().ok();
        Ok(())
    }

    fn set_env(env: &mut Vec<(String, String)>, key: &str, val: String) {
        if let Some(existing) = env.iter_mut().find(|(k, _)| k == key) {
            existing.1 = val;
        } else {
            env.push((key.to_owned(), val));
        }
    }

    fn inject_integration_env(shell_name: &str, script: &str, env: &mut Vec<(String, String)>) {
        let suffix = Self::integration_suffix();
        let tmp = std::env::temp_dir();

        match shell_name {
            "bash" => {
                // Write a wrapper that sources the user's ~/.bashrc first
                // (so --rcfile does not skip user config), then our integration.
                let path: PathBuf = tmp.join(format!("zepix_bash_{suffix}.sh"));
                let wrapped = format!(
                    "if [[ -f \"$HOME/.bashrc\" ]]; then source \"$HOME/.bashrc\"; fi\n{script}\n"
                );
                match Self::write_integration_file(&path, &wrapped) {
                    Ok(()) => {
                        Self::set_env(env, "BASH_ENV", path.to_string_lossy().into_owned())
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write bash integration script")
                    },
                }
            },
            "zsh" => {
                // zsh uses ZDOTDIR to find its rc files. Create a temp dir,
                // preserve .zshenv/.zprofile/.zlogin for login shells, and
                // write .zshrc that restores ZDOTDIR and sources ~/.zshrc + integration.
                let zdotdir: PathBuf = tmp.join(format!("zepix_zdotdir_{suffix}"));
                if let Err(err) = fs::create_dir_all(&zdotdir) {
                    tracing::warn!(error = %err, path = %zdotdir.display(), "failed to create zsh integration temp dir");
                    return;
                }
                let script_path: PathBuf = zdotdir.join("zepix_integration.zsh");
                let zshrc_path: PathBuf = zdotdir.join(".zshrc");
                if let Err(err) = Self::write_integration_file(&script_path, script) {
                    tracing::warn!(error = %err, path = %script_path.display(), "failed to write zsh integration script");
                    return;
                }
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zshenv"),
                    "if [[ -f \"${ZDOTDIR_ORIG:-$HOME}/.zshenv\" ]]; then source \"${ZDOTDIR_ORIG:-$HOME}/.zshenv\"; fi\n",
                );
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zprofile"),
                    "if [[ -f \"${ZDOTDIR_ORIG:-$HOME}/.zprofile\" ]]; then source \"${ZDOTDIR_ORIG:-$HOME}/.zprofile\"; fi\n",
                );
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zlogin"),
                    "if [[ -f \"${ZDOTDIR_ORIG:-$HOME}/.zlogin\" ]]; then source \"${ZDOTDIR_ORIG:-$HOME}/.zlogin\"; fi\n",
                );
                let zshrc_content = format!(
                    "ZDOTDIR=\"${{ZDOTDIR_ORIG:-$HOME}}\"\n\
                     [[ -f \"$ZDOTDIR/.zshrc\" ]] && source \"$ZDOTDIR/.zshrc\"\n\
                     source \"{}\"\n",
                    script_path.to_string_lossy()
                );
                match Self::write_integration_file(&zshrc_path, &zshrc_content) {
                    Ok(()) => {
                        let orig = std::env::var("ZDOTDIR")
                            .unwrap_or_else(|_| std::env::var("HOME").unwrap_or_default());
                        Self::set_env(env, "ZDOTDIR_ORIG", orig);
                        Self::set_env(env, "ZDOTDIR", zdotdir.to_string_lossy().into_owned());
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %zshrc_path.display(), "failed to write zsh integration .zshrc")
                    },
                }
            },
            "fish" => {
                let path: PathBuf = tmp.join(format!("zepix_fish_{suffix}.fish"));
                match Self::write_integration_file(&path, script) {
                    Ok(()) => Self::set_env(
                        env,
                        "ZEPIX_FISH_INTEGRATION_SCRIPT",
                        path.to_string_lossy().into_owned(),
                    ),
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write fish integration script")
                    },
                }
            },
            "nushell" | "nu" => {
                let path: PathBuf = tmp.join(format!("zepix_nu_{suffix}.nu"));
                match Self::write_integration_file(&path, script) {
                    Ok(()) => Self::set_env(
                        env,
                        "ZEPIX_NUSHELL_INTEGRATION_SCRIPT",
                        path.to_string_lossy().into_owned(),
                    ),
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write nushell integration script")
                    },
                }
            },
            _ => {
                // POSIX sh: use the ENV variable (sourced by most POSIX shells
                // for interactive sessions).
                let path: PathBuf = tmp.join(format!("zepix_sh_{suffix}.sh"));
                match Self::write_integration_file(&path, script) {
                    Ok(()) => Self::set_env(env, "ENV", path.to_string_lossy().into_owned()),
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write posix integration script")
                    },
                }
            },
        }
    }

    /// Builds the base environment variable list for a new PTY process.
    ///
    /// Includes:
    /// - Protected environment variables from [`ShellIntegration::environment`].
    /// - User-defined environment variables.
    fn base_env(envs: &HashMap<String, String>) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = std::env::vars().collect();
        let mut protected = FxHashSet::default();

        for (key, val) in
            ShellIntegration::environment(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
                .into_iter()
        {
            protected.insert(key.clone());
            // Replace or append protected values.
            if let Some(existing) = env.iter_mut().find(|(k, _)| k == &key) {
                existing.1 = val;
            } else {
                env.push((key, val));
            }
        }

        for (key, val) in envs.iter().filter(|(k, _)| !protected.contains(*k)) {
            if let Some(existing) = env.iter_mut().find(|(k, _)| k == key) {
                existing.1 = val.clone();
            } else {
                env.push((key.clone(), val.clone()));
            }
        }

        env
    }
}

impl Default for Shell {
    fn default() -> Self {
        let shell_path = Self::detect_shell();
        let shell_name = Path::new(&shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh")
            .to_owned();
        let script = Self::detect_integration_script(&shell_path);
        let mut envs = Self::base_env(&HashMap::new());
        if !script.is_empty() {
            Self::inject_integration_env(&shell_name, script, &mut envs);
        }
        Self {
            shell_name,
            command: shell_path,
            args: Vec::new(),
            envs,
            login: true,
        }
    }
}

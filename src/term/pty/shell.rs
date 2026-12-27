use std::{
    collections::HashMap,
    ffi::CStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use navix_pty::ShellIntegration;
use rustc_hash::FxHashSet;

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
        let mut args = args.to_vec();
        let mut effective_login = login;
        if !script.is_empty() {
            Self::inject_integration(
                &shell_name,
                script,
                login,
                &mut args,
                &mut env,
                &mut effective_login,
            );
        }

        Ok(Self {
            command: command.into(),
            args,
            envs: env,
            login: effective_login,
            shell_name,
        })
    }

    fn valid_shell_path(path: &str) -> bool {
        !path.is_empty() && Path::new(path).is_file()
    }

    fn passwd_shell() -> Option<String> {
        let uid = unsafe { libc::getuid() };
        let pwd = unsafe { libc::getpwuid(uid) };
        if pwd.is_null() || unsafe { *pwd }.pw_shell.is_null() {
            return None;
        }
        let shell_ptr = unsafe { *pwd }.pw_shell;
        let c_str = unsafe { CStr::from_ptr(shell_ptr) };
        c_str
            .to_str()
            .ok()
            .filter(|s| Self::valid_shell_path(s))
            .map(str::to_owned)
    }

    fn env_shell() -> Option<String> {
        std::env::var("SHELL")
            .ok()
            .filter(|s| Self::valid_shell_path(s))
    }

    /// Detects the default user shell deterministically.
    ///
    /// On Linux the account login shell from `/etc/passwd` is authoritative:
    /// desktop/OrbStack-like launchers can inherit a stale `$SHELL` (often
    /// `/bin/sh` or a host-only path). On macOS prefer `$SHELL`, then passwd.
    /// Finally fall back to `/bin/bash` when available on Linux, otherwise
    /// `/bin/sh`.
    fn detect_shell() -> String {
        #[cfg(target_os = "linux")]
        if let Some(shell) = Self::passwd_shell() {
            return shell;
        }
        if let Some(shell) = Self::env_shell() {
            return shell;
        }
        if let Some(shell) = Self::passwd_shell() {
            return shell;
        }
        #[cfg(target_os = "linux")]
        for candidate in ["/bin/bash", "/usr/bin/bash", "/bin/sh", "/usr/bin/sh"] {
            if Self::valid_shell_path(candidate) {
                return candidate.to_owned();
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
    /// - **bash**: `BASH_ENV` points to the script file. Bash sources this for every
    ///   non-interactive shell too, but the script guards itself with `[[ "$-" != *i* ]]`.
    /// - **zsh**: `ZDOTDIR` points to a temp directory containing `.zshrc`. Zsh sources
    ///   `$ZDOTDIR/.zshrc` instead of `~/.zshrc`, so we write a stub that sources the real
    ///   `~/.zshrc` first, then the integration.
    /// - **fish / others**: `NAVIX_INTEGRATION_SCRIPT` is set so that fish's config.fish can pick
    ///   it up via `source $NAVIX_INTEGRATION_SCRIPT`. For POSIX shells, POSIX sh sources `ENV` if
    ///   set.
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
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all().ok();
        Ok(())
    }

    fn create_private_root(root: &Path) -> std::io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        // Non-recursive `create` fails if an attacker pre-created `root` in /tmp
        // and guarantees the root directory itself has 0700 permissions.
        builder.create(root)
    }

    fn create_private_subdir(root: &Path, rel: &Path) -> std::io::Result<PathBuf> {
        Self::create_private_root(root)?;
        let full = root.join(rel);
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&full)?;
        Ok(full)
    }

    fn prepend_xdg_data_dir(env: &mut Vec<(String, String)>, dir: &Path) {
        let dir_str = dir.to_string_lossy();
        let existing = env
            .iter()
            .find(|(k, _)| k == "XDG_DATA_DIRS")
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
            .unwrap_or("/usr/local/share:/usr/share");
        let combined = format!("{dir_str}:{existing}");
        Self::set_env(env, "XDG_DATA_DIRS", combined);
    }

    fn set_env(env: &mut Vec<(String, String)>, key: &str, val: String) {
        if let Some(existing) = env.iter_mut().find(|(k, _)| k == key) {
            existing.1 = val;
        } else {
            env.push((key.to_owned(), val));
        }
    }

    fn inject_integration(
        shell_name: &str,
        script: &str,
        login: bool,
        args: &mut Vec<String>,
        env: &mut Vec<(String, String)>,
        effective_login: &mut bool,
    ) {
        let suffix = Self::integration_suffix();
        let tmp = std::env::temp_dir();

        match shell_name {
            "bash" => {
                // Skip --rcfile injection if the user explicitly passed -c,
                // --norc, --rcfile, --init-file, -l/--login, or positional args
                // so we never break non-interactive or custom bash invocations.
                let skip_rcfile = args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "-c" | "--norc" | "--rcfile" | "--init-file" | "-l" | "--login" | "--"
                    ) || !a.starts_with('-')
                });
                if skip_rcfile {
                    return;
                }
                let path: PathBuf = tmp.join(format!("navix_bash_{suffix}.sh"));
                let preamble = if login {
                    "if [[ -f /etc/profile ]]; then source /etc/profile; fi\n\
                     if [[ -f \"$HOME/.bash_profile\" ]]; then source \"$HOME/.bash_profile\";\n\
                     elif [[ -f \"$HOME/.bash_login\" ]]; then source \"$HOME/.bash_login\";\n\
                     elif [[ -f \"$HOME/.profile\" ]]; then source \"$HOME/.profile\"; fi\n"
                } else {
                    "if [[ -f \"$HOME/.bashrc\" ]]; then source \"$HOME/.bashrc\"; fi\n"
                };
                let wrapped = format!("{preamble}{script}\n");
                match Self::write_integration_file(&path, &wrapped) {
                    Ok(()) => {
                        args.insert(0, path.to_string_lossy().into_owned());
                        args.insert(0, "--rcfile".into());
                        *effective_login = false;
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write bash integration script")
                    },
                }
            },
            "zsh" => {
                // Zsh uses ZDOTDIR to locate startup files. Create a 0700 temp
                // dir, forward .zshenv/.zprofile/.zlogin to the user's real
                // ZDOTDIR, and restore (or unset) ZDOTDIR in .zshrc before
                // sourcing the user's .zshrc + our integration (matching Ghostty).
                let zdotdir: PathBuf = tmp.join(format!("navix_zdotdir_{suffix}"));
                if let Err(err) = Self::create_private_root(&zdotdir) {
                    tracing::warn!(error = %err, path = %zdotdir.display(), "failed to create zsh integration temp dir");
                    return;
                }
                let script_path: PathBuf = zdotdir.join("navix_integration.zsh");
                let zshrc_path: PathBuf = zdotdir.join(".zshrc");
                if let Err(err) = Self::write_integration_file(&script_path, script) {
                    tracing::warn!(error = %err, path = %script_path.display(), "failed to write zsh integration script");
                    return;
                }
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zshenv"),
                    "if [[ -f \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zshenv\" ]]; then source \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zshenv\"; fi\n",
                );
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zprofile"),
                    "if [[ -f \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zprofile\" ]]; then source \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zprofile\"; fi\n",
                );
                let _ = Self::write_integration_file(
                    &zdotdir.join(".zlogin"),
                    "if [[ -f \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zlogin\" ]]; then source \"${NAVIX_ZDOTDIR_ORIG:-$HOME}/.zlogin\"; fi\n",
                );
                let zshrc_content = format!(
                    "if [[ -n \"${{NAVIX_ZDOTDIR_ORIG+x}}\" ]]; then\n\
                       ZDOTDIR=\"$NAVIX_ZDOTDIR_ORIG\"\n\
                       unset NAVIX_ZDOTDIR_ORIG\n\
                     else\n\
                       unset ZDOTDIR\n\
                     fi\n\
                     _navix_user_zdotdir=\"${{ZDOTDIR:-$HOME}}\"\n\
                     [[ -f \"$_navix_user_zdotdir/.zshrc\" ]] && source \"$_navix_user_zdotdir/.zshrc\"\n\
                     unset _navix_user_zdotdir\n\
                     source \"{}\"\n",
                    script_path.to_string_lossy()
                );
                match Self::write_integration_file(&zshrc_path, &zshrc_content) {
                    Ok(()) => {
                        if let Some((_, orig)) = env.iter().find(|(k, _)| k == "ZDOTDIR").cloned() {
                            Self::set_env(env, "NAVIX_ZDOTDIR_ORIG", orig);
                        }
                        Self::set_env(env, "ZDOTDIR", zdotdir.to_string_lossy().into_owned());
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %zshrc_path.display(), "failed to write zsh integration .zshrc")
                    },
                }
            },
            "fish" => {
                // Fish automatically sources *.fish files in
                // $XDG_DATA_DIRS/fish/vendor_conf.d/ on startup (Ghostty's
                // zero-config Fish injection mechanism). The script strips this
                // temporary directory back out of XDG_DATA_DIRS immediately.
                let xdg_root: PathBuf = tmp.join(format!("navix_fish_xdg_{suffix}"));
                let conf_dir = match Self::create_private_subdir(
                    &xdg_root,
                    Path::new("fish/vendor_conf.d"),
                ) {
                    Ok(dir) => dir,
                    Err(err) => {
                        tracing::warn!(error = %err, path = %xdg_root.display(), "failed to create fish vendor_conf.d dir");
                        return;
                    },
                };
                let path = conf_dir.join("navix-shell-integration.fish");
                match Self::write_integration_file(&path, script) {
                    Ok(()) => {
                        Self::prepend_xdg_data_dir(env, &xdg_root);
                        Self::set_env(
                            env,
                            "NAVIX_FISH_XDG_DIR",
                            xdg_root.to_string_lossy().into_owned(),
                        );
                        Self::set_env(
                            env,
                            "NAVIX_FISH_INTEGRATION_SCRIPT",
                            path.to_string_lossy().into_owned(),
                        );
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write fish integration script")
                    },
                }
            },
            "nushell" | "nu" => {
                // Nushell 0.99+ autoloads *.nu files from
                // $XDG_DATA_DIRS/nushell/vendor/autoload/.
                let xdg_root: PathBuf = tmp.join(format!("navix_nu_xdg_{suffix}"));
                let autoload_dir = match Self::create_private_subdir(
                    &xdg_root,
                    Path::new("nushell/vendor/autoload"),
                ) {
                    Ok(dir) => dir,
                    Err(err) => {
                        tracing::warn!(error = %err, path = %xdg_root.display(), "failed to create nushell vendor autoload dir");
                        return;
                    },
                };
                let path = autoload_dir.join("navix-shell-integration.nu");
                match Self::write_integration_file(&path, script) {
                    Ok(()) => {
                        Self::prepend_xdg_data_dir(env, &xdg_root);
                        Self::set_env(
                            env,
                            "NAVIX_NU_XDG_DIR",
                            xdg_root.to_string_lossy().into_owned(),
                        );
                        Self::set_env(
                            env,
                            "NAVIX_NUSHELL_INTEGRATION_SCRIPT",
                            path.to_string_lossy().into_owned(),
                        );
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, path = %path.display(), "failed to write nushell integration script")
                    },
                }
            },
            _ => {
                // POSIX sh: use the ENV variable (sourced by interactive POSIX shells).
                let path: PathBuf = tmp.join(format!("navix_sh_{suffix}.sh"));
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
        if let Ok(cwd) = std::env::current_dir()
            && let Some(cwd_str) = cwd.to_str()
            && let Some((_, pwd)) = env.iter_mut().find(|(k, _)| k == "PWD")
            && pwd != cwd_str
        {
            *pwd = cwd_str.to_owned();
        }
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
        let mut args = Vec::new();
        let mut login = true;
        if !script.is_empty() {
            Self::inject_integration(&shell_name, script, true, &mut args, &mut envs, &mut login);
        }
        Self {
            shell_name,
            command: shell_path,
            args,
            envs,
            login,
        }
    }
}

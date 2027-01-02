use clap::{Parser, Subcommand, ValueEnum};
use directories::ProjectDirs;

/// Command-line arguments for the terminal emulator.
#[derive(Parser)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Path to the configuration file.
    #[arg(short, long, value_name = "PATH", default_value_t = Self::default_config_path())]
    pub config: String,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Start the Navix terminal emulator.
    Run {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Edit the configuration in an interactive terminal UI.
    Config {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Print the Navix version.
    Version,
    /// Print diagnostic information for bug reports.
    Debug {
        /// Include local config and log file paths.
        #[arg(long)]
        paths: bool,
    },
    /// Internal detached helper for Quick Terminal.
    #[command(hide = true)]
    QuickTerminal {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Internal IPC client for Quick Terminal (compositor keybindings/fallback).
    #[command(hide = true)]
    QuickTerminalCtl {
        #[arg(value_enum)]
        action: QuickTerminalCtl,
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Copy a file or directory (always recursive) between macOS host and the running Linux VM (use
    /// `vm:<path>`).
    #[cfg(target_os = "macos")]
    Cp {
        /// Source path (`host/path` or `vm:/guest/path`).
        #[arg(value_name = "SRC")]
        src: Option<String>,
        /// Destination path (`vm:/guest/path` or `host/path`).
        #[arg(value_name = "DST")]
        dst: Option<String>,
        /// Overwrite an existing destination file or directory of the same type.
        #[arg(short, long)]
        force: bool,
        /// Directory names or relative paths to exclude when copying a directory (repeatable;
        /// `.git` is excluded by default).
        #[arg(long = "exclude-dir", value_name = "DIR", num_args = 1.., action = clap::ArgAction::Append)]
        exclude_dir: Vec<String>,
        /// Include `.git` directories (excluded by default).
        #[arg(long = "include-git")]
        include_git: bool,
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
    },
    /// Internal supervisor daemon for the macOS Linux VM.
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    LinuxVmDaemon {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
        /// Owning Navix GUI process ID to watch for abnormal exit.
        #[arg(long)]
        parent_pid: Option<u32>,
        /// Optional fallback slot tag when a leaked daemon could not be terminated.
        #[arg(long)]
        slot: Option<u32>,
    },
    /// Internal pane attach bridge for Linux Machine tabs.
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    LinuxAttach {
        /// Path to the configuration file.
        #[arg(short, long, value_name = "PATH")]
        config: Option<String>,
        /// Initial working directory inside the Linux VM.
        #[arg(long)]
        cwd: Option<String>,
        /// Optional control socket path override.
        #[arg(long)]
        socket: Option<String>,
        /// Owning main Navix GUI process ID so daemon lifetime tracks the window, not a single
        /// pane.
        #[arg(long)]
        gui_pid: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum QuickTerminalCtl {
    Toggle,
    Show,
    Hide,
    Reload,
}

impl Args {
    /// Returns the default OS-specific configuration path.
    pub fn default_config_path() -> String {
        ProjectDirs::from("", "", "run.navix")
            .and_then(|dirs| {
                dirs.config_dir()
                    .join(concat![env!("CARGO_PKG_NAME"), ".yaml"])
                    .to_str()
                    .map(String::from)
            })
            .unwrap_or_else(|| format!("{}.yaml", env!("CARGO_PKG_NAME")))
    }
}

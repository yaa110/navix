use std::process::ExitCode;

use clap::Parser;
use navix::{
    cmd::{Args, Commands, Terminal},
    manifest::Config,
    quick_terminal::process,
    settings_host::NavixHost,
};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

fn main() -> ExitCode {
    let args = Args::parse();

    match args.command {
        Some(Commands::Config { config }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = navix_settings::run_config_tui::<Config, NavixHost>(&conf_path) {
                eprintln!("failed to run settings editor: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        Some(Commands::Run { config }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = Terminal::run(conf_path) {
                eprintln!("failed to run the terminal: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        Some(Commands::Version) => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        },
        Some(Commands::Debug { paths }) => {
            if let Err(err) = navix::cmd::run(&args.config, paths) {
                eprintln!("failed to collect debug information: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        Some(Commands::QuickTerminal { config }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = process::run_helper(conf_path) {
                eprintln!("failed to run quick terminal helper: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        Some(Commands::QuickTerminalCtl { action, config }) => {
            let conf_path = config.unwrap_or(args.config);
            use navix::{cmd::QuickTerminalCtl, quick_terminal::controller};
            let result = match action {
                QuickTerminalCtl::Toggle => controller::request_toggle(&conf_path),
                QuickTerminalCtl::Show => controller::request_show(&conf_path),
                QuickTerminalCtl::Hide => controller::request_hide(&conf_path),
                QuickTerminalCtl::Reload => controller::request_reload(&conf_path),
            };
            if let Err(err) = result {
                eprintln!("quick terminal control failed: {err}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        #[cfg(target_os = "macos")]
        Some(Commands::Cp {
            src,
            dst,
            force,
            exclude_dir,
            include_git,
            config,
        }) => {
            let conf_path = config.unwrap_or(args.config);
            let res = navix::linux_vm::cp::resolve_cp_cli_args(src, dst, exclude_dir).and_then(
                |(src, dst, exclude_dirs)| {
                    let opts = navix::linux_vm::cp::CpOptions {
                        force,
                        exclude_dirs,
                        include_git,
                    };
                    navix::linux_vm::cp::run_cp(&conf_path, &src, &dst, &opts)
                },
            );
            if let Err(err) = res {
                eprintln!("cp failed: {err:#}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        #[cfg(target_os = "macos")]
        Some(Commands::LinuxVmDaemon {
            config,
            parent_pid,
            slot,
        }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = navix::linux_vm::daemon::run_daemon(&conf_path, parent_pid, slot) {
                eprintln!("linux vm daemon failed: {err:#}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        #[cfg(target_os = "macos")]
        Some(Commands::LinuxAttach {
            config,
            cwd,
            socket,
            gui_pid,
        }) => {
            let conf_path = config.unwrap_or(args.config);
            if let Err(err) = navix::linux_vm::attach::run_attach(&conf_path, cwd, socket, gui_pid)
            {
                eprintln!("linux machine attach failed: {err:#}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        },
        None => {
            if let Err(err) = Terminal::run(args.config) {
                eprintln!("failed to run the terminal: {err}");
                return ExitCode::FAILURE;
            }
        },
    }

    ExitCode::SUCCESS
}

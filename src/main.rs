use std::process::ExitCode;

use clap::Parser;
use navix::cmd::{Args, Terminal};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

/// Application entry point for the Navix terminal emulator.
fn main() -> ExitCode {
    let args = Args::parse();

    if let Err(err) = match args.command {
        Some(_) => {
            // TODO
            Ok(())
        },
        #[cfg(debug_assertions)]
        None => Terminal::run(args.config),
        #[cfg(not(debug_assertions))]
        None => Terminal::run(Args::default_config_path()),
    } {
        tracing::error!(error = %err, "failed to run the terminal");
        return ExitCode::FAILURE;
    };

    ExitCode::SUCCESS
}

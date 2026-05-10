use clap::Parser;
use navix::cmd::{Args, Terminal};
use std::process::ExitCode;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("This application only supports Linux and macOS.");

fn main() -> ExitCode {
    let args = Args::parse();

    if let Err(err) = match args.command {
        Some(_) => {
            // TODO
            Ok(())
        }
        None => Terminal::run(if cfg!(debug_assertions) {
            args.config
        } else {
            Args::default_config_path()
        }),
    } {
        tracing::error!(error = %err, "failed to run the terminal");
        return ExitCode::FAILURE;
    };

    ExitCode::SUCCESS
}

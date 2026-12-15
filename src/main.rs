use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::error::CliError;

mod claude;
mod cmd_auth;
mod cmd_init;
mod cmd_status;
mod connection;
mod dialog;
mod error;
mod github;
mod server;
mod style;

/// Connect coding agent sessions on this machine to Gage
#[derive(Parser)]
#[command(name = "gage-connect", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set up Gage on this computer
    ///
    /// First run asks before anything is changed, then shows a code to
    /// approve on GitHub, which says who you are. A later run brings
    /// setup up to date without questions.
    Init(cmd_init::InitArgs),

    /// Show connection to Gage
    Status,

    /// Manage identity
    Auth {
        #[command(subcommand)]
        command: cmd_auth::AuthCommand,
    },
}

fn main() -> ExitCode {
    // Every spinner and bar renders with the Gage theme
    dialog::install_theme();
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Init(args) => cmd_init::run(args),
        Command::Status => cmd_status::run(),
        Command::Auth { command } => cmd_auth::run(command),
    };
    exit_code(result)
}

/// The one place a command's outcome becomes process state.
fn exit_code(result: Result<(), CliError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Exit { code, message }) => {
            if let Some(message) = message {
                eprintln!("{message}");
            }
            ExitCode::from(code)
        }
        Err(CliError::Other(e)) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn command_definitions_are_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn version_names_program_and_version() {
        let version = Cli::command().render_version();
        let number = version.trim_end().strip_prefix("gage-connect ").unwrap();
        assert!(number.split('.').count() == 3, "{number}");
    }
}

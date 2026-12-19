use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::client::Client;
use crate::error::CliError;

mod agent;
mod applet;
mod browser_login;
mod client;
mod cmd_auth;
mod cmd_background;
mod cmd_config;
mod cmd_delete;
mod cmd_init;
mod cmd_mcp;
mod cmd_query;
mod cmd_run;
mod cmd_sessions;
mod cmd_status;
mod collect;
mod config;
mod credential;
mod dialog;
mod error;
#[cfg(test)]
mod fake_server;
mod first_copy;
#[cfg(target_os = "macos")]
mod launchd;
mod process;
mod program;
mod push;
mod release;
mod screen;
mod server;
mod service;
mod stop;
mod style;
#[cfg(windows)]
mod windows_user;
mod wire;

/// Connect coding agent sessions on this machine to Gage
#[derive(Parser)]
#[command(name = "gage-connect", version = release::INSTALLED)]
struct Cli {
    /// Server to talk to [default: the one logged in to, otherwise
    /// https://gage.io]
    #[arg(long, env = "GAGE_SERVER", value_name = "URL", global = true)]
    server: Option<String>,

    /// What the agents on Windows give, where GAGE_HOME cannot be set
    #[arg(long, value_name = "DIR", hide = true)]
    gage_home: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set up Gage on this computer
    ///
    /// Signs you in with GitHub, asks which agents to use and how much to
    /// copy, and lets your coding agents search it. Then copies your latest
    /// sessions and asks to keep Gage running. Run it again to change an
    /// answer.
    Init(cmd_init::InitArgs),

    /// Keep Gage running in the background from each login on
    ///
    /// Installs a service of your user, and an icon in the menu bar of
    /// macOS, or in the system tray when your desktop has one.
    Background {
        #[command(subcommand)]
        command: Option<cmd_background::BackgroundCommand>,
    },

    /// Stop copying sessions until it is resumed
    Pause,

    /// Copy sessions again after a pause or a deletion
    Resume,

    /// Start Gage in the background after it was stopped
    Start,

    /// Stop Gage in the background until the next login
    Stop,

    /// Show or set how far back sessions are copied
    History {
        /// A number of days, or all
        #[arg(value_name = "DAYS|all")]
        history: Option<cmd_background::History>,
    },

    /// Show or set the sources that sessions are copied from
    Sources {
        /// The sources, as named by status
        names: Vec<String>,
    },

    /// Show or edit the Gage config
    Config(cmd_config::ConfigArgs),

    /// Show what is set up, running, and copied
    ///
    /// Compares the installed version with the latest release on GitHub,
    /// and the sessions of each source with those the server has.
    Status {
        /// Show the sessions the server has, by site
        #[arg(long)]
        stored: bool,
    },

    /// Send sessions to the server as they change, until stopped
    ///
    /// Sends what the server lacks, then looks for changes every few
    /// seconds. It can be stopped at any time, and continues where it was
    /// when it is run again.
    Run(cmd_run::RunArgs),

    /// Send sessions to the server once
    ///
    /// Sends only what the server lacks, so a push that was cut off
    /// continues when it is run again.
    Push(cmd_sessions::PushArgs),

    /// List the sessions of a source, latest first
    List {
        /// Source to list, as named by status (optional with --stored)
        #[arg(required_unless_present = "stored")]
        source: Option<String>,

        /// List the sessions the server has, from every site
        ///
        /// SOURCE is then a type of session, such as claude.
        #[arg(long)]
        stored: bool,
    },

    /// Query the sessions on the server with SQL
    ///
    /// Reads statements from a prompt when none is given. Type \\? there
    /// for help.
    Query(cmd_query::QueryArgs),

    /// Connect your coding agents to the server
    Mcp {
        #[command(subcommand)]
        command: cmd_mcp::McpCommand,
    },

    /// Delete all of your data on the server
    ///
    /// Deletes the sessions of every site, after asking. Sessions on this
    /// computer are not touched, and it stays logged in. Copying pauses on
    /// every computer until you resume it there.
    Delete {
        /// Do not ask
        #[arg(short, long)]
        yes: bool,
    },

    /// Remove Gage Connect from this computer
    Uninstall {
        /// Skip prompts
        #[arg(short, long)]
        yes: bool,
    },

    /// What the applet runs before it ends
    #[command(hide = true)]
    StopService,

    /// What the installer runs
    #[command(hide = true)]
    Installed,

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
    if let Some(home) = &cli.gage_home {
        // SAFETY: no other thread was started yet
        unsafe { env::set_var("GAGE_HOME", home) };
    }
    exit_code(run(&cli))
}

fn run(cli: &Cli) -> Result<(), CliError> {
    let credential = cmd_auth::load()?;
    let logged_in = credential.as_ref().map(|c| c.server.as_str());
    let client = Client::new(&server::url(cli.server.as_deref(), logged_in));
    match &cli.command {
        Command::Init(args) => cmd_init::run(&client, args),
        Command::Status { stored: false } => cmd_status::run(&client),
        Command::Status { stored: true } => cmd_status::run_stored(&client),
        Command::Run(args) => cmd_run::run(&client, args),
        Command::Push(args) => cmd_sessions::push(&client, args),
        Command::List {
            source: Some(source),
            stored: false,
        } => cmd_sessions::list(source),
        Command::List { source, .. } => cmd_sessions::list_stored(&client, source.as_deref()),
        Command::Query(args) => cmd_query::run(&client, args),
        Command::Mcp { command } => cmd_mcp::run(command, &client),
        Command::Delete { yes } => cmd_delete::run(&client, *yes),
        Command::Background { command } => cmd_background::run(command.as_ref(), &client),
        Command::Pause => cmd_background::pause(),
        Command::Resume => cmd_background::resume(),
        Command::Start => cmd_background::start(),
        Command::StopService => cmd_background::stop_service(),
        Command::Stop => cmd_background::stop(),
        Command::History { history } => cmd_background::history(*history),
        Command::Sources { names } => cmd_background::sources(names),
        Command::Config(args) => cmd_config::run(args),
        Command::Uninstall { yes } => cmd_background::uninstall(*yes),
        Command::Installed => cmd_background::installed(&client),
        Command::Auth { command } => cmd_auth::run(command, &client),
    }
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
    fn push_takes_named_sessions_or_a_selection() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(["gage-connect", "push"].iter().chain(args)).is_ok()
        };
        assert!(parse(&[]));
        assert!(parse(&["claude", "abc", "def"]));
        assert!(parse(&["-d", "7", "-n", "10"]));
        assert!(!parse(&["claude", "abc", "--days", "7"]));
        assert!(!parse(&["claude", "abc", "--limit", "1"]));
    }

    #[test]
    fn list_needs_a_source_unless_stored() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(["gage-connect", "list"].iter().chain(args)).is_ok()
        };
        assert!(!parse(&[]));
        assert!(parse(&["claude"]));
        assert!(parse(&["--stored"]));
        assert!(parse(&["claude", "--stored"]));
    }

    #[test]
    fn version_names_program_and_version() {
        let version = Cli::command().render_version();
        let number = version.trim_end().strip_prefix("gage-connect ").unwrap();
        assert_eq!(number, release::INSTALLED);
        assert!(number.split('.').count() >= 3, "{number}");
    }
}

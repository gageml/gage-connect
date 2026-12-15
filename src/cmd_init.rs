//! The `init` command: the dialog that sets Gage up on this computer.
//!
//! The first run says what Gage does and asks before anything happens.
//! After a yes the user proves who they are on GitHub. Every run then
//! adds the Gage server to Claude Code and records the connection, so
//! a later run brings an existing setup up to date without questions.
//! Copying sessions is not built yet.

use anyhow::Context;
use clap::Args;
use cliclack as cli;
use console::Term;

use crate::claude;
use crate::cmd_auth;
use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;
use crate::server;
use gage_connect::connection::{self, Connection};

#[derive(Args)]
pub struct InitArgs {
    /// Skip prompts
    #[arg(short, long)]
    pub yes: bool,
}

pub fn run(args: InitArgs) -> Result<(), CliError> {
    let path = connection::path();
    let connection = Connection::load(&path).context("reading the connection record")?;
    match connection {
        Some(connection) => dialog::run("Gage setup", || update_dialog(connection)),
        None => dialog::run("Welcome to Gage", || first_dialog(&args)),
    }
}

/// The first run: nothing is connected yet.
fn first_dialog(args: &InitArgs) -> Result<DialogResult, DialogError> {
    cli::log::info(dialog::wrap_text(&Term::stdout(), WELCOME))?;
    dialog::confirm_prompt(args.yes, CONNECT, true)?;
    let login = cmd_auth::approved_login()?;
    set_up(&login)?;
    Ok(format!("Connected as {login}").into())
}

/// A later run: the user is known, so nothing is asked.
fn update_dialog(connection: Connection) -> Result<DialogResult, DialogError> {
    cli::log::step(format!("Connected as {}", connection.login))?;
    set_up(&connection.login)?;
    Ok("Setup is up to date".into())
}

/// What Gage does, shown before the first question.
const WELCOME: &str = "Gage copies your coding agent sessions from this computer to Gage. \
                       From there you can search them.";

/// The question that starts setup.
const CONNECT: &str = "Connect to Gage?";

/// Everything setup installs for the user `login`. Each step replaces
/// what an earlier run installed.
fn set_up(login: &str) -> Result<(), DialogError> {
    let server = server::url();
    let claude_code = add_to_claude_code(&server)?;
    Connection {
        login: login.to_string(),
        server: Some(server),
        claude_code,
    }
    .save(&connection::path())
    .context("recording the connection")?;
    Ok(())
}

/// Add the Gage server to Claude Code when Claude Code is installed.
/// Returns whether it was added.
fn add_to_claude_code(server: &str) -> Result<bool, DialogError> {
    let Some(claude) = claude::find_claude() else {
        cli::log::remark("Claude Code was not found, so Gage was not added to it")?;
        return Ok(false);
    };
    claude::add_server(&claude, &server::mcp_url(server)).context("adding Gage to Claude Code")?;
    cli::log::step("Added Gage to Claude Code")?;
    Ok(true)
}

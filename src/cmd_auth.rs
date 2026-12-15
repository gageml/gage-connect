//! The `auth` commands: who this computer is connected to Gage as.
//!
//! The user proves who they are on GitHub. The program shows a code,
//! the user approves it on a GitHub page in any browser, and GitHub
//! then gives the user's login name.

use std::fs;
use std::io::ErrorKind;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Subcommand;
use cliclack as cli;
use console::style;

use crate::connection::{self, Connection};
use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;
use crate::github::{self, Approval, DeviceCode};

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Connect as a GitHub user
    ///
    /// Shows a code to approve on GitHub, which says who you are.
    Login,

    /// Disconnect this computer
    Logout,

    /// Show connected user
    Status,
}

pub fn run(command: AuthCommand) -> Result<(), CliError> {
    match command {
        AuthCommand::Login => dialog::run("Connect to Gage", login_dialog),
        AuthCommand::Logout => logout(),
        AuthCommand::Status => status(),
    }
}

fn login_dialog() -> Result<DialogResult, DialogError> {
    let path = connection::path();
    let login = approved_login()?;
    let connection = match Connection::load(&path).context("reading the connection record")? {
        Some(connection) => Connection {
            login: login.clone(),
            ..connection
        },
        None => Connection {
            login: login.clone(),
            server: None,
            claude_code: false,
        },
    };
    connection.save(&path).context("recording the connection")?;
    Ok(format!("Connected as {login}").into())
}

fn logout() -> Result<(), CliError> {
    match fs::remove_file(connection::path()) {
        Ok(()) => println!("Disconnected"),
        Err(e) if e.kind() == ErrorKind::NotFound => println!("{NOT_CONNECTED}"),
        Err(e) => return Err(anyhow::Error::new(e).context("removing the connection record"))?,
    }
    Ok(())
}

fn status() -> Result<(), CliError> {
    let connection =
        Connection::load(&connection::path()).context("reading the connection record")?;
    match connection {
        Some(connection) => println!("Connected as {}", connection.login),
        None => println!("{NOT_CONNECTED}"),
    }
    Ok(())
}

const NOT_CONNECTED: &str = "Not connected";

/// Show a code for the user to approve on GitHub, wait for the
/// approval, and return the login name of the user who gave it.
pub fn approved_login() -> Result<String, DialogError> {
    let code = github::request_device_code().context("asking GitHub for a code")?;
    cli::log::step(format!(
        "Open {} and enter {}",
        code.verification_uri,
        style(&code.user_code).bold()
    ))?;
    let spinner = cli::spinner();
    spinner.start("Waiting...");
    let approval = wait_for_approval(&code);
    spinner.clear();
    let token = approval?;
    Ok(github::login(&token).context("asking GitHub who approved")?)
}

/// Ask GitHub about the code at the interval GitHub named until the
/// user answers, the code expires, or Ctrl+C is pressed. Returns the
/// token an approval gives.
fn wait_for_approval(code: &DeviceCode) -> Result<String, DialogError> {
    let deadline = Instant::now() + Duration::from_secs(code.expires_in);
    let mut interval = Duration::from_secs(code.interval);
    loop {
        pause(interval)?;
        if Instant::now() >= deadline {
            return Err(DialogError::Failed(EXPIRED.to_string()));
        }
        match github::poll_approval(code).context("asking GitHub about the code")? {
            Approval::Approved(token) => return Ok(token),
            Approval::Pending => {}
            Approval::SlowDown => interval += SLOW_DOWN,
            Approval::Denied => return Err(DialogError::Failed(DENIED.to_string())),
            Approval::Expired => return Err(DialogError::Failed(EXPIRED.to_string())),
        }
    }
}

/// Sleep for `duration` in short slices, so that Ctrl+C ends the wait
/// within one slice.
fn pause(duration: Duration) -> Result<(), DialogError> {
    let end = Instant::now() + duration;
    while Instant::now() < end {
        if dialog::interrupted() {
            return Err(DialogError::Canceled);
        }
        thread::sleep(PAUSE_SLICE);
    }
    Ok(())
}

const PAUSE_SLICE: Duration = Duration::from_millis(100);

/// What GitHub asks a program to add to its interval when it says the
/// questions are coming too fast.
const SLOW_DOWN: Duration = Duration::from_secs(5);

const DENIED: &str = "The connection was not approved";
const EXPIRED: &str = "The code expired. Run the command again.";

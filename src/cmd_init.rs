//! The `init` command: the dialog that connects this computer to Gage.
//!
//! The dialog says what Gage does and asks before anything happens.
//! After a yes the user proves who they are on GitHub, and the
//! connection is recorded. Copying sessions is not built yet.

use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Args;
use cliclack as cli;
use console::{Term, style};

use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;
use gage_connect::connection::{self, Connection};
use gage_connect::github::{self, Approval, DeviceCode};

#[derive(Args)]
pub struct InitArgs {
    /// Skip prompts
    #[arg(short, long)]
    pub yes: bool,
}

pub fn run(args: InitArgs) -> Result<(), CliError> {
    dialog::run("Welcome to Gage", || init_dialog(&args))
}

fn init_dialog(args: &InitArgs) -> Result<DialogResult, DialogError> {
    cli::log::info(dialog::wrap_text(&Term::stdout(), WELCOME))?;
    dialog::confirm_prompt(args.yes, CONNECT, true)?;
    let login = approved_login()?;
    Connection {
        login: login.clone(),
    }
    .save(&connection::path())
    .context("recording the connection")?;
    Ok(format!("Connected as {login}").into())
}

/// What Gage does, shown before the first question.
const WELCOME: &str = "Gage copies your coding agent sessions from this computer to Gage. \
                       From there you can search them.";

/// The question that starts setup.
const CONNECT: &str = "Connect to Gage?";

/// Show a code for the user to approve on GitHub, wait for the
/// approval, and return the login name of the user who gave it.
fn approved_login() -> Result<String, DialogError> {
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
const EXPIRED: &str = "The code expired. Run gage-connect init again.";

//! The `auth` commands: who this computer is logged in to Gage as.
//!
//! The user logs in through the browser on this computer (see
//! [`browser_login`]). Where there is none, such as over SSH, the program
//! shows a code, the user approves it on a GitHub page in any browser, and
//! GitHub then gives a token. Either way the Gage server gives a secret of
//! its own, which is what this computer keeps.

use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use clap::{Args, Subcommand};
use cliclack as cli;
use console::style;
use gage_connect::connection::{self, Connection};
use gage_connect::github::{self, Approval, DeviceCode};

use crate::browser_login;
use crate::client::{Client, not_logged_in};
use crate::credential::{self, Credential};
use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;
use crate::wire::{LoggedIn, Login};

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Log in as a GitHub user
    ///
    /// Opens your browser, which is then logged in to Gage too. Over SSH,
    /// shows a code to approve on GitHub instead. Does nothing when this
    /// computer is already logged in. Later commands use the server that
    /// this logged in to.
    Login(LoginArgs),

    /// Log out this computer
    Logout,

    /// Ask the server who this computer is logged in as
    Status,
}

#[derive(Args, Default)]
pub struct LoginArgs {
    /// Log in with a code to enter on GitHub, in any browser
    #[arg(long)]
    device_code: bool,
}

pub fn run(command: &AuthCommand, client: &Client) -> Result<(), CliError> {
    match command {
        AuthCommand::Login(args) => dialog::run("Log in to Gage", || login_dialog(client, args)),
        AuthCommand::Logout => logout(),
        AuthCommand::Status => status(client),
    }
}

fn login_dialog(client: &Client, args: &LoginArgs) -> Result<DialogResult, DialogError> {
    let login = ensure_login(client, args)?;
    let path = connection::path();
    let earlier = Connection::load(&path).context("reading the connection record")?;
    Connection {
        login: login.clone(),
        server: Some(client.server().to_string()),
        claude_code: earlier.is_some_and(|c| c.claude_code),
    }
    .save(&path)
    .context("recording the connection")?;
    Ok(format!("Logged in to {} as {login}", client.server()).into())
}

fn logout() -> Result<(), CliError> {
    match forget()? {
        Some(credential) => println!("Logged out of {}", credential.server),
        None => println!("Not logged in"),
    }
    Ok(())
}

/// Give up the login of this computer. Returns what it was.
pub fn forget() -> anyhow::Result<Option<Credential>> {
    let credential = load()?;
    if let Some(credential) = &credential {
        revoke(credential);
        Credential::remove(&credential::path()).context("removing the credential")?;
    }
    Connection::remove(&connection::path()).context("removing the connection record")?;
    Ok(credential)
}

fn status(client: &Client) -> Result<(), CliError> {
    let server = client.server();
    match logged_in_as(client)? {
        Some(login) => {
            println!("Logged in to {server} as {login}");
            return Ok(());
        }
        None if load_for(client)?.is_none() => println!("Not logged in to {server}"),
        None => {
            println!("Login to {server} is no longer valid. Run: gage-connect auth login");
        }
    }
    Err(CliError::exit(1))
}

/// The login of the user, who is asked to log in when this computer is not
/// logged in to the server.
pub fn ensure_login(client: &Client, args: &LoginArgs) -> Result<String, DialogError> {
    // Asked even with no secret, so that a server that is down is found
    // before the user goes to the browser.
    match logged_in_as(client)? {
        Some(login) => Ok(login),
        None => log_in(client, args),
    }
}

/// Have the user log in, and keep the server's secret in place of any
/// earlier one. Returns the user's login.
fn log_in(client: &Client, args: &LoginArgs) -> Result<String, DialogError> {
    let logged_in = if args.device_code || !browser_login::is_available() {
        login_through_github(client)?
    } else {
        browser_login::log_in(client)?
    };
    let Some(logged_in) = logged_in else {
        return Err(DialogError::Failed(format!(
            "{} refused the login",
            client.server()
        )));
    };
    let earlier = load()?;
    Credential {
        server: client.server().to_string(),
        secret: logged_in.secret,
    }
    .save(&credential::path())
    .context("keeping the credential")?;
    if let Some(earlier) = earlier {
        revoke(&earlier);
    }
    Ok(logged_in.login)
}

/// Have the user approve a code on GitHub, and log in with the token that
/// gives. `None` is a refusal by the server.
fn login_through_github(client: &Client) -> Result<Option<LoggedIn>, DialogError> {
    let github_token = approved_token()?;
    // As the page of a login in a browser is told it.
    let name = gethostname::gethostname().into_string().ok();
    Ok(client.login(&Login::GitHub { github_token, name })?)
}

/// Have the server that issued `credential` forget it. A failure is only
/// reported, because this computer gives the secret up either way.
fn revoke(credential: &Credential) {
    if let Err(e) = Client::new(&credential.server).logout(&credential.secret) {
        eprintln!(
            "{} may still accept this computer's old secret: {e:#}",
            credential.server
        );
    }
}

/// The credential this computer has, for whichever server.
pub fn load() -> anyhow::Result<Option<Credential>> {
    Credential::load(&credential::path()).context("reading the credential")
}

/// The credential that `client`'s server issued, if there is one.
fn load_for(client: &Client) -> anyhow::Result<Option<Credential>> {
    Ok(load()?.filter(|credential| credential.server == client.server()))
}

/// The credential for `client`'s server, or an error that says to log in.
pub fn credential(client: &Client) -> anyhow::Result<Credential> {
    load_for(client)?.ok_or_else(|| anyhow!(not_logged_in(client.server())))
}

/// Ask the server who this computer is logged in as. `None` is nobody.
pub fn logged_in_as(client: &Client) -> anyhow::Result<Option<String>> {
    let credential = load_for(client)?;
    client.status(credential.as_ref().map(|c| c.secret.as_str()))
}

/// Show a code for the user to approve on GitHub, wait for the approval,
/// and return the token it gives.
fn approved_token() -> Result<String, DialogError> {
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
    approval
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

const DENIED: &str = "The login was not approved";
const EXPIRED: &str = "The code expired. Run the command again.";

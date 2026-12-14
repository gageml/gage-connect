//! The `init` command: the dialog that connects this machine to Gage.
//!
//! The dialog is a demonstration. It contacts nothing and writes
//! nothing: the identity, the source, and the counts are fixed values,
//! and each wait is a pause.

use std::thread;
use std::time::Duration;

use clap::Args;
use cliclack as cli;

use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;

#[derive(Args)]
pub struct InitArgs {
    /// Skip prompts
    ///
    /// Answers each prompt with yes: sessions are uploaded and
    /// background service is installed.
    #[arg(short, long)]
    pub yes: bool,
}

pub fn run(args: InitArgs) -> Result<(), CliError> {
    dialog::run("Connect to Gage", || init_dialog(&args))
}

fn init_dialog(args: &InitArgs) -> Result<DialogResult, DialogError> {
    cli::log::remark("Demonstration: nothing is contacted or changed")?;
    sign_in()?;
    dialog::step_list(
        "Session sources",
        [format!(
            "{DEMO_SOURCE}  {DEMO_SOURCE_PATH}  {DEMO_SESSIONS} sessions"
        )],
    )?;
    dialog::confirm_prompt(args.yes, "Upload these sessions to Gage?", false)?;
    upload()?;
    let background = dialog::ask(
        args.yes,
        "Keep sessions up to date in the background?",
        false,
    )?;
    if background {
        pause_with(
            "Installing background service",
            "Background service running",
        );
    }
    pause_with(
        "Registering Gage with Claude Code",
        "Gage registered with Claude Code",
    );
    Ok(outro(background).into())
}

/// The device sign-in: a link and a code to enter in any browser, then
/// a wait until the sign-in is approved there.
fn sign_in() -> Result<(), DialogError> {
    dialog::step_list(
        "Sign in with GitHub",
        [
            format!("Open {DEMO_DEVICE_URL}"),
            format!("Enter code {DEMO_DEVICE_CODE}"),
        ],
    )?;
    pause_with(
        "Waiting for approval",
        &format!("Signed in as {DEMO_LOGIN}"),
    );
    dialog::step_value("Server", DEMO_SERVER)?;
    Ok(())
}

fn upload() -> Result<(), DialogError> {
    let bar = cli::progress_bar(DEMO_SESSIONS);
    bar.start("Uploading sessions");
    for _ in 0..DEMO_SESSIONS {
        thread::sleep(UPLOAD_PAUSE);
        bar.inc(1);
    }
    bar.stop(format!("Uploaded {DEMO_SESSIONS} sessions"));
    Ok(())
}

/// A spinner labeled `label` for one pause, then `done` as its step
/// line.
fn pause_with(label: &str, done: &str) {
    let spinner = cli::spinner();
    spinner.start(label);
    thread::sleep(STEP_PAUSE);
    spinner.stop(done);
}

fn outro(background: bool) -> &'static str {
    if background {
        "Connected. Claude can query these sessions from any machine."
    } else {
        "Uploaded once. Run gage-connect init again to keep sessions up to date."
    }
}

const DEMO_DEVICE_URL: &str = "https://github.com/login/device";
const DEMO_DEVICE_CODE: &str = "WDJB-MJHT";
const DEMO_LOGIN: &str = "octocat";
const DEMO_SERVER: &str = "https://gage.example";
const DEMO_SOURCE: &str = "Claude Code";
const DEMO_SOURCE_PATH: &str = "~/.claude";
const DEMO_SESSIONS: u64 = 48;

const STEP_PAUSE: Duration = Duration::from_millis(1500);
const UPLOAD_PAUSE: Duration = Duration::from_millis(60);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outro_without_background_says_how_to_continue() {
        assert!(outro(false).contains("gage-connect init"));
        assert!(outro(true).starts_with("Connected"));
    }
}

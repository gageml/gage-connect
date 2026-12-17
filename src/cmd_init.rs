//! The `init` command: the dialog that sets Gage up on this computer.
//!
//! The user signs in and chooses what is copied. The coding agents are then
//! given access to it, and after that the copying starts, as the `run`
//! command does it. A later run asks again, with the earlier answer
//! selected.

use std::io::{self, IsTerminal};

use anyhow::Context;
use clap::Args;
use cliclack as cli;
use console::{Term, style};
use gage_connect::connection::{self, Connection};

use crate::agent;
use crate::client::Client;
use crate::cmd_auth::{self, LoginArgs};
use crate::cmd_run::{self, RunArgs};
use crate::collect;
use crate::config::{self, Config, ConnectConfig};
use crate::credential;
use crate::dialog::{self, DialogError};
use crate::error::CliError;

#[derive(Args)]
pub struct InitArgs {
    /// Skip prompts
    #[arg(short, long)]
    pub yes: bool,

    #[command(flatten)]
    pub login: LoginArgs,
}

pub fn run(client: &Client, args: &InitArgs) -> Result<(), CliError> {
    let is_first = Connection::load(&connection::path())
        .context("reading the connection record")?
        .is_none();
    let title = if is_first {
        "Welcome to Gage"
    } else {
        "Gage setup"
    };
    let mut is_starting = false;
    dialog::run(title, || {
        set_up(client, args, is_first)?;
        if cmd_run::is_running()? {
            return Ok(
                "Setup is done. Gage is already running. Restart it to use your choices.".into(),
            );
        }
        is_starting = true;
        Ok("Setup is done".into())
    })?;
    // The dialog also ends without an error when the user cancels it.
    if is_starting {
        cmd_run::run(client, &RunArgs::default())?;
    }
    Ok(())
}

fn set_up(client: &Client, args: &InitArgs, is_first: bool) -> Result<(), DialogError> {
    let yes = args.yes;
    if !yes && !io::stdin().is_terminal() {
        return Err(DialogError::Failed(dialog::NOT_A_TERMINAL.to_string()));
    }
    let config = Config::load(&config::path())?;
    let term = Term::stdout();
    let welcome = dialog::wrap_text(&term, &welcome(client.server()));
    // Each line is styled by itself, since the dialog draws a bar between.
    let privacy: Vec<_> = dialog::wrap_text(&term, PRIVACY)
        .lines()
        .map(|line| style(line).bold().to_string())
        .collect();
    cli::log::info(format!("{welcome}\n\n{}", privacy.join("\n")))?;
    if is_first {
        dialog::confirm_prompt(yes, "Set up Gage on this computer?", true)?;
    }
    let login = cmd_auth::ensure_login(client, &args.login)?;
    cli::log::step(format!("Signed in as {login}"))?;

    let sources = choose_sources(&config, yes)?;

    let spinner = cli::spinner();
    spinner.start("Configuring Gage...");
    let result = configure(client, login, sources);
    spinner.clear();
    for failure in result? {
        cli::log::warning(failure)?;
    }
    Ok(())
}

/// Keep the user's choice and give the coding agents access. Returns what
/// to tell the user of the agents for which that failed. It does not stop
/// setup, since copying works without it.
fn configure(
    client: &Client,
    login: String,
    sources: Option<Vec<String>>,
) -> anyhow::Result<Vec<String>> {
    ConnectConfig { sources }.save(&config::path())?;
    // A login from before there was a file for the agents has none.
    cmd_auth::credential(client)?
        .save(&credential::path())
        .context("keeping the credential")?;
    let added = agent::add_to_all(client.server());
    Connection {
        login,
        server: Some(client.server().to_string()),
        claude_code: agent::has_claude(&added),
    }
    .save(&connection::path())
    .context("recording the connection")?;
    Ok(added
        .into_iter()
        .filter_map(|(agent, result)| {
            let e = result.err()?;
            Some(format!("{} cannot use Gage: {e:#}", agent.label()))
        })
        .collect())
}

/// What Gage does, shown at the start of every run.
fn welcome(server: &str) -> String {
    let host = server.split_once("://").map_or(server, |(_, host)| host);
    format!(
        "Gage securely copies your coding agent sessions to a private workspace on {host}. \
         Your coding agents can then search all of your past work, from any of your computers."
    )
}

const PRIVACY: &str = "Gage keeps your sessions private and never shares them with anyone else.";

/// Ask which of the sources that have sessions are copied. `None` is all,
/// which is the answer when there are no sessions to ask about.
fn choose_sources(config: &Config, yes: bool) -> Result<Option<Vec<String>>, DialogError> {
    let earlier = config.connect.sources.as_ref();
    let mut found = Vec::new();
    for source in collect::known(config).0 {
        match source.sessions() {
            Ok(sessions) if sessions.is_empty() => {}
            Ok(sessions) => found.push((source.name, sessions.len())),
            Err(e) => {
                let label = agent::label(&source.name);
                cli::log::warning(format!("Sessions of {label} cannot be read: {e:#}"))?;
            }
        }
    }
    if found.is_empty() {
        cli::log::remark("There are no sessions on this computer yet")?;
        return Ok(earlier.cloned());
    }
    let is_chosen = |name: &String| earlier.is_none_or(|names| names.contains(name));
    let initial: Vec<_> = found
        .iter()
        .map(|(n, _)| n.clone())
        .filter(is_chosen)
        .collect();
    let mut chosen = if yes {
        initial
    } else {
        let width = found.iter().map(|(n, _)| agent::label(n).len()).max();
        let width = width.unwrap_or(0);
        let mut prompt = cli::multiselect("Which sessions do you want to copy?")
            .initial_values(initial)
            .required(true);
        for (name, count) in &found {
            let noun = if *count == 1 { "session" } else { "sessions" };
            let label = format!("{:width$}  {count:>6} {noun}", agent::label(name));
            prompt = prompt.item(name.clone(), label, "");
        }
        prompt.interact()?
    };
    // What was chosen before and was not asked about stays chosen.
    let asked = |name: &String| found.iter().any(|(n, _)| n == name);
    chosen.extend(earlier.into_iter().flatten().filter(|n| !asked(n)).cloned());
    Ok(Some(chosen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_welcome_names_the_server_the_sessions_go_to() {
        assert!(welcome("https://gage.io").contains("workspace on gage.io."));
        assert!(welcome("http://127.0.0.1:3000").contains("workspace on 127.0.0.1:3000."));
    }
}

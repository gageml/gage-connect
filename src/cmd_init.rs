//! The `init` command: the dialog that sets Gage up on this computer.
//!
//! The user signs in, and chooses the agents and how much is copied. The
//! agents are then given access to it and the latest sessions are copied.
//! After that Gage is installed to run in the background, when the user
//! wants that. A later run asks again, with the earlier answer selected.

use std::cmp::Reverse;
use std::io::{self, IsTerminal};

use anyhow::Context;
use chrono::{DateTime, FixedOffset, Local, SubsecRound};
use clap::Args;
use cliclack as cli;
use console::{Term, style};
use gage_connect::connection::{self, Connection};
use gage_connect::state::Control;

use crate::agent;
use crate::applet;
use crate::client::Client;
use crate::cmd_auth::{self, LoginArgs};
use crate::cmd_background::{self, Installed};
use crate::cmd_run;
use crate::cmd_sessions::{human_size, sources_named};
use crate::collect;
use crate::config::{self, Config};
use crate::credential;
use crate::dialog::{self, DialogError, DialogResult};
use crate::error::CliError;
use crate::first_copy;
use crate::service;

#[derive(Args, Default)]
pub struct InitArgs {
    /// Skip prompts
    #[arg(short, long)]
    pub yes: bool,

    #[command(flatten)]
    pub login: LoginArgs,
}

/// How many sessions are copied when the user does not want all of them, and
/// how many are copied before the user is asked about the background.
const LATEST: usize = 100;

pub fn run(client: &Client, args: &InitArgs) -> Result<(), CliError> {
    let title = if cmd_background::is_first()? {
        "Welcome to Gage"
    } else {
        "Gage setup"
    };
    dialog::run(title, || set_up(client, args))
}

fn set_up(client: &Client, args: &InitArgs) -> Result<DialogResult, DialogError> {
    let yes = args.yes;
    if !yes && !io::stdin().is_terminal() {
        return Err(DialogError::Failed(dialog::NOT_A_TERMINAL.to_string()));
    }
    let mut config = Config::load(&config::path())?;
    let term = Term::stdout();
    let welcome = dialog::wrap_text(&term, &welcome(client.server()));
    // Each line is styled by itself, since the dialog draws a bar between.
    let privacy: Vec<_> = dialog::wrap_text(&term, PRIVACY)
        .lines()
        .map(|line| style(line).bold().to_string())
        .collect();
    cli::log::info(format!("{welcome}\n\n{}", privacy.join("\n")))?;
    dialog::confirm_prompt(yes, "Continue?", true)?;
    let login = cmd_auth::ensure_login(client, &args.login)?;
    cli::log::step(format!("Signed in as {login}"))?;

    config.connect.sources = choose_sources(&config, yes)?;
    config.connect.since = choose_history(&config, yes)?;

    let spinner = cli::spinner();
    spinner.start("Configuring Gage...");
    let result = configure(client, login, &config);
    spinner.clear();
    for failure in result? {
        cli::log::warning(failure)?;
    }

    let was_running = cmd_run::is_running()?;
    let mut left = 0;
    if was_running {
        cli::log::step("Gage is running and goes on with your choices")?;
    } else {
        left = copy(client, &config, Some(LATEST))?;
    }
    if was_running && !is_service_installed()? {
        // Only one can run, so the service would fail beside it.
        cli::log::info(format!(
            "Gage stops when you close its terminal. To keep it running, stop it and run: {}",
            cmd_background::shown("background")
        ))?;
    } else if !was_running && !keep_running(yes)? && left > 0 {
        copy(client, &config, None)?;
    }

    let width = first_copy::box_width();
    let prompts: Vec<_> = first_copy::PROMPTS
        .iter()
        .flat_map(|prompt| first_copy::prompt_box(prompt, width))
        .collect();
    cli::log::info(format!(
        "Start a new session in your coding agent and ask:\n{}",
        prompts.join("\n")
    ))?;
    Ok("Setup is done".into())
}

fn is_service_installed() -> anyhow::Result<bool> {
    Ok(service::is_available() && service::state()? != service::State::NotInstalled)
}

/// Copy sessions and say how many. Returns how many are left.
fn copy(client: &Client, config: &Config, limit: Option<usize>) -> Result<usize, DialogError> {
    let Some(copied) = first_copy::run(client, config, limit)? else {
        return Err(DialogError::Failed(
            "Stopped. To go on, run: gage-connect init".to_string(),
        ));
    };
    if let Some(reason) = &copied.reason {
        let sessions = count(copied.failed);
        cli::log::warning(format!("{sessions} could not be copied. {reason}"))?;
    }
    if copied.sessions > 0 {
        cli::log::step(format!("Copied {}", count(copied.sessions)))?;
    }
    Ok(copied.left)
}

fn count(sessions: usize) -> String {
    let noun = if sessions == 1 { "session" } else { "sessions" };
    format!("{sessions} {noun}")
}

/// Ask to keep Gage running, in the way that this system has. Returns
/// whether it does.
fn keep_running(yes: bool) -> Result<bool, DialogError> {
    let term = Term::stdout();
    if !service::is_available() {
        cli::log::info(dialog::wrap_text(
            &term,
            "This system cannot keep Gage running in the background.",
        ))?;
        show_commands(false)?;
        return Ok(false);
    }
    let (about, question) = if applet::is_available() {
        (
            "Gage can copy new sessions as you work. Its icon shows what is copied. Click it to \
             pause, change what is copied, delete your data, or quit. It starts when you log in.",
            format!("Add Gage to your {}?", applet::PLACE),
        )
    } else {
        (
            "Gage can copy new sessions as you work, as a service of your user that starts when \
             you log in.",
            "Install the Gage service?".to_string(),
        )
    };
    cli::log::info(dialog::wrap_text(&term, about))?;
    if !yes && !cli::confirm(question).initial_value(true).interact()? {
        show_commands(true)?;
        return Ok(false);
    }
    let installed = cmd_background::install()?;
    cli::log::step(cmd_background::describe(installed))?;
    if cfg!(target_os = "linux") && installed == Installed::ServiceAlone {
        cli::log::info(
            "It stops when you log out. To keep it running, run: loginctl enable-linger",
        )?;
    }
    Ok(true)
}

/// Say how to copy sessions without the background service.
fn show_commands(can_install: bool) -> io::Result<()> {
    let mut text = format!(
        "To copy new sessions, run: {}",
        cmd_background::shown("push")
    );
    if can_install {
        text += &format!(
            "\nTo add Gage later, run: {}",
            cmd_background::shown("background")
        );
    }
    cli::log::info(text)
}

/// Keep the user's choice and give the chosen agents access. Returns what
/// to tell the user of the agents for which that failed. It does not stop
/// setup, since copying works without it.
fn configure(client: &Client, login: String, config: &Config) -> anyhow::Result<Vec<String>> {
    config.connect.save(&config::path())?;
    // The user wants sessions copied, also when their data was deleted.
    Control::default()
        .save()
        .context("keeping that sessions are copied")?;
    // A login from before there was a file for the agents has none.
    cmd_auth::credential(client)?
        .save(&credential::path())
        .context("keeping the credential")?;
    let types: Vec<_> = sources_named(config, &[])?
        .iter()
        .map(|source| source.collector.session_type())
        .collect();
    let added = agent::add_to(client.server(), |agent| types.contains(&agent.name()));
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
         Then you have instant access to everything you've discussed, decided, and built."
    )
}

const PRIVACY: &str = "Gage keeps your sessions private and never shares them with anyone.";

/// Ask which agents Gage is for: those that have sessions or are installed.
/// `None` is all, which is the answer when there are none to ask about.
fn choose_sources(config: &Config, yes: bool) -> Result<Option<Vec<String>>, DialogError> {
    let earlier = config.connect.sources.as_ref();
    let mut found = Vec::new();
    for source in collect::known(config).0 {
        match source.sessions() {
            Ok(sessions) if sessions.is_empty() && !agent::is_installed(&source.name) => {}
            Ok(sessions) => found.push((source.name, sessions.len())),
            Err(e) => {
                let label = agent::label(&source.name);
                cli::log::warning(format!("Sessions of {label} cannot be read: {e:#}"))?;
            }
        }
    }
    if found.is_empty() {
        cli::log::remark("There are no coding agents on this computer yet")?;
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
        let mut prompt = cli::multiselect("Which agents do you want to use with Gage?")
            .initial_values(initial)
            .required(true);
        for (name, sessions) in &found {
            let noun = if *sessions == 1 {
                "session"
            } else {
                "sessions"
            };
            let label = format!("{:width$}  {sessions:>6} {noun}", agent::label(name));
            prompt = prompt.item(name.clone(), label, "");
        }
        prompt.interact()?
    };
    // What was chosen before and was not asked about stays chosen.
    let asked = |name: &String| found.iter().any(|(n, _)| n == name);
    chosen.extend(earlier.into_iter().flatten().filter(|n| !asked(n)).cloned());
    Ok(Some(chosen))
}

/// Ask how far back sessions are copied. `None` is all of them, which is the
/// answer when there are few. The answer is a time and not a number of
/// sessions, so that it stays the same as new sessions come.
fn choose_history(
    config: &Config,
    yes: bool,
) -> Result<Option<DateTime<FixedOffset>>, DialogError> {
    let earlier = config.connect.since;
    let mut sessions: Vec<_> = sources_named(config, &[])?
        .iter()
        .filter_map(|source| source.sessions().ok())
        .flatten()
        .collect();
    sessions.sort_by_key(|session| Reverse(session.modified));
    let Some(oldest) = sessions.get(LATEST - 1) else {
        return Ok(earlier);
    };
    if sessions.len() == LATEST {
        return Ok(earlier);
    }
    let local = DateTime::<Local>::from(oldest.modified).trunc_subsecs(0);
    let latest = Some(local.fixed_offset());
    // One that was set up before copies all when it has no time.
    let is_first = cmd_background::is_first()?;
    let initial = if is_first { latest } else { earlier };
    if yes {
        return Ok(initial);
    }
    let size = sessions.iter().map(|session| session.size).sum();
    let mut prompt = cli::select("How much of your history do you want to copy?");
    if let Some(since) = earlier {
        prompt = prompt.item(earlier, format!("As now: since {}", day(since)), "");
    }
    if latest != earlier {
        prompt = prompt.item(
            latest,
            format!(
                "Latest {LATEST} sessions (back to {})",
                day(local.fixed_offset())
            ),
            "",
        );
    }
    let all = format!(
        "Everything ({} sessions, {})",
        sessions.len(),
        human_size(size)
    );
    prompt = prompt.item(None, all, "").initial_value(initial);
    let chosen = prompt.interact()?;
    cli::log::remark("New sessions are always copied")?;
    Ok(chosen)
}

fn day(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local).format("%b %-d, %Y").to_string()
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

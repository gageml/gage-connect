//! Commands that manage Gage on this computer once it is set up: what keeps
//! it running, pausing it, and what is copied.

use std::env;
#[cfg(unix)]
use std::path::Path;

use anyhow::{Context, anyhow};
use chrono::{DateTime, Days, FixedOffset, Local, SubsecRound};
use clap::Subcommand;
use cliclack as cli;
use console::style;
use gage_connect::connection::{self, Connection};
use gage_connect::state::Control;

use crate::agent;
use crate::applet;
use crate::client::Client;
use crate::cmd_auth;
use crate::cmd_init::{self, InitArgs};
use crate::cmd_run;
use crate::cmd_sessions::sources_named;
use crate::collect;
use crate::config::{self, Config};
use crate::dialog::{self, DialogError};
use crate::error::CliError;
use crate::program;
use crate::release;
use crate::service::{self, State};
#[cfg(windows)]
use crate::windows_user;

#[derive(Subcommand)]
pub enum BackgroundCommand {
    /// Stop Gage and remove it from what starts at login
    ///
    /// The program and your choices stay.
    Remove,
}

/// What was installed to keep Gage running.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Installed {
    WithApplet,
    ServiceAlone,
}

/// Install the service, and the applet where the desktop has a place for it.
pub fn install() -> anyhow::Result<Installed> {
    let program = env::current_exe().context("finding this program")?;
    service::install(&program)?;
    if !applet::is_available() {
        return Ok(Installed::ServiceAlone);
    }
    applet::install()?;
    Ok(Installed::WithApplet)
}

pub fn run(command: Option<&BackgroundCommand>, client: &Client) -> Result<(), CliError> {
    match command {
        None => add(client),
        Some(BackgroundCommand::Remove) => {
            let service = service::uninstall()?;
            if applet::uninstall()? || service {
                println!("Gage is stopped and does not start at login");
            } else {
                println!("Gage was not installed in the background");
            }
            Ok(())
        }
    }
}

fn add(client: &Client) -> Result<(), CliError> {
    cmd_auth::credential(client)?;
    if !service::is_available() {
        return Err(anyhow!("{NO_SERVICES}").into());
    }
    if service::state()? == State::NotInstalled && cmd_run::is_running()? {
        return Err(anyhow!("stop the 'gage-connect run' that is running first").into());
    }
    println!("{}", describe(install()?));
    Ok(())
}

pub const NO_SERVICES: &str = "this system has no service manager for your user. \
                               To copy sessions, run: gage-connect run";

pub fn describe(installed: Installed) -> String {
    match installed {
        Installed::WithApplet if cfg!(windows) => {
            format!(
                "Gage is running. It is in your {}, where Windows may put it \
                 among the hidden icons (^)",
                applet::PLACE
            )
        }
        Installed::WithApplet => format!("Gage is running. It is in your {}", applet::PLACE),
        Installed::ServiceAlone => "Gage is running in the background".to_string(),
    }
}

pub fn pause() -> Result<(), CliError> {
    let mut control = Control::load().context("reading what is set")?;
    control.is_paused = true;
    control.save().context("pausing")?;
    println!("Copying is paused. To resume it, run: gage-connect resume");
    Ok(())
}

pub fn resume() -> Result<(), CliError> {
    let mut control = Control::load().context("reading what is set")?;
    control.resume();
    control.save().context("resuming")?;
    if cmd_run::is_running()? {
        println!("Copying goes on");
    } else {
        println!("Copying is no longer paused. Gage is not running");
    }
    Ok(())
}

/// How far back sessions are copied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum History {
    All,
    Days(u32),
}

impl std::str::FromStr for History {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "all" => Ok(Self::All),
            days => match days.parse() {
                Ok(days) if days > 0 => Ok(Self::Days(days)),
                _ => Err("give a number of days, or all".to_string()),
            },
        }
    }
}

pub fn history(history: Option<History>) -> Result<(), CliError> {
    let path = config::path();
    let mut config = Config::load(&path)?;
    if let Some(history) = history {
        config.connect.since = match history {
            History::All => None,
            History::Days(days) => {
                let since = Local::now()
                    .checked_sub_days(Days::new(days.into()))
                    .ok_or_else(|| anyhow!("{days} days is too long ago"))?;
                Some(since.fixed_offset().trunc_subsecs(0))
            }
        };
        config.connect.save(&path)?;
    }
    println!("{}", history_text(config.connect.since));
    Ok(())
}

pub fn history_text(since: Option<DateTime<FixedOffset>>) -> String {
    match since {
        None => "All of your sessions are copied".to_string(),
        Some(since) => format!(
            "Sessions are copied that changed since {}",
            since.with_timezone(&Local).format("%Y-%m-%d %H:%M")
        ),
    }
}

/// Choose the sources to copy from.
pub fn sources(names: &[String]) -> Result<(), CliError> {
    let path = config::path();
    let mut config = Config::load(&path)?;
    // Fails for one that there is not.
    let chosen = sources_named(&config, names)?;
    if !names.is_empty() {
        config.connect.sources = Some(chosen.into_iter().map(|s| s.name).collect());
        config.connect.save(&path)?;
    }
    let chosen = config.connect.sources.as_ref();
    for source in collect::known(&config).0 {
        let is_chosen = chosen.is_none_or(|names| names.contains(&source.name));
        println!(
            "{}  {}",
            if is_chosen {
                "copied    "
            } else {
                "not copied"
            },
            source.name
        );
    }
    Ok(())
}

/// What the installer runs once the program is in place. A computer that is
/// set up goes on as it was, with the new version.
pub fn installed(client: &Client) -> Result<(), CliError> {
    // One that was canceled is not set up, also when the user had logged in.
    if is_first()? || cmd_auth::load()?.is_none() {
        return cmd_init::run(client, &InitArgs::default());
    }
    println!("Gage Connect {} is installed", release::INSTALLED);
    if service::is_available() && service::state()? != State::NotInstalled {
        println!("{}", describe(install()?));
    } else if cmd_run::is_running()? {
        println!("To use it, stop the 'gage-connect run' that is running, and run it again");
    } else {
        println!("To keep it running in the background, run: gage-connect background");
    }
    #[cfg(windows)]
    if let Some(dir) = env::current_exe().context("finding this program")?.parent() {
        windows_user::remove_replaced(dir).context("removing the earlier version")?;
    }
    Ok(())
}

/// Remove Gage Connect from this computer.
pub fn uninstall(yes: bool) -> Result<(), CliError> {
    dialog::run("Uninstall Gage Connect", || {
        cli::log::info(dialog::wrap_text(
            &console::Term::stdout(),
            "This removes the program, its login, and Gage from your coding agents. \
             The sessions on this computer stay, and so does what was copied to Gage. \
             To delete that too, cancel and run 'gage-connect delete' first.",
        ))?;
        dialog::confirm_prompt(yes, "Uninstall Gage Connect?", false)?;
        remove_all()?;
        Ok("Gage Connect is removed".into())
    })
}

fn remove_all() -> Result<(), DialogError> {
    if service::is_available() {
        service::uninstall()?;
    }
    applet::uninstall()?;
    if cmd_run::is_running()? {
        return Err(DialogError::Failed(
            "Stop the 'gage-connect run' that is running first".to_string(),
        ));
    }
    for (agent, result) in agent::remove_from_all() {
        match result {
            Ok(agent::Removed::Done) => {}
            Ok(agent::Removed::ByHand(how)) => {
                cli::log::warning(format!("{}: {how}", agent.label()))?;
            }
            Err(e) => cli::log::warning(format!("{}: {e:#}", agent.label()))?,
        }
    }
    cmd_auth::forget()?;
    remove_programs()?;
    Ok(())
}

#[cfg(windows)]
fn remove_programs() -> anyhow::Result<()> {
    windows_user::remove_programs(&applet::program()?)
}

#[cfg(unix)]
fn remove_programs() -> anyhow::Result<()> {
    let program = env::current_exe().context("finding this program")?;
    for path in [applet::program()?, program] {
        remove_file(&path)?;
    }
    Ok(())
}

#[cfg(unix)]
fn remove_file(path: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// How the user runs this program: by its name when the shell finds it.
pub fn command_name() -> String {
    let name = env!("CARGO_PKG_NAME");
    let Ok(program) = env::current_exe() else {
        return name.to_string();
    };
    let is_found = program::find(name)
        .is_some_and(|found| found.canonicalize().ok() == program.canonicalize().ok());
    if is_found {
        name.to_string()
    } else {
        program.display().to_string()
    }
}

/// Say of Gage in the background whether it runs, for `status`.
pub fn standing() -> String {
    if !service::is_available() {
        return "Not available".to_string();
    }
    let state = match service::state() {
        Ok(State::NotInstalled) => {
            return "Not installed (run gage-connect background)".to_string();
        }
        Ok(State::Stopped) => "Stopped until next login",
        Ok(State::Running) => "Running",
        Err(e) => return format!("Unknown: {e:#}"),
    };
    let paused = match Control::load() {
        Ok(control) if control.is_deleted => " (paused, data was deleted)",
        Ok(control) if control.is_paused => " (paused)",
        _ => "",
    };
    format!("{state}{paused}")
}

/// Say where the icon of Gage is, for `status`.
pub fn icon() -> &'static str {
    if !applet::is_installed() {
        "Not installed"
    } else if cfg!(target_os = "macos") {
        "Menu bar"
    } else {
        "System tray"
    }
}

/// Start what is installed, as after it was stopped.
pub fn start() -> Result<(), CliError> {
    if service::state()? == State::NotInstalled {
        return Err(anyhow!("Gage is not installed. Run: gage-connect background").into());
    }
    service::start()?;
    println!("Gage is running");
    Ok(())
}

pub fn stop_service() -> Result<(), CliError> {
    if service::is_available() && service::state()? == State::Running {
        service::stop()?;
    }
    Ok(())
}

pub fn stop() -> Result<(), CliError> {
    stop_service()?;
    applet::stop()?;
    println!("Gage is stopped until the next login");
    Ok(())
}

/// Whether this computer was set up before.
pub fn is_first() -> anyhow::Result<bool> {
    Ok(Connection::load(&connection::path())
        .context("reading the connection record")?
        .is_none())
}

/// A command as it is shown in text.
pub fn shown(command: &str) -> String {
    style(format!("{} {command}", command_name()))
        .bold()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_a_number_of_days_or_all() {
        assert_eq!("all".parse(), Ok(History::All));
        assert_eq!("30".parse(), Ok(History::Days(30)));
        for text in ["0", "-1", "month", ""] {
            assert!(text.parse::<History>().is_err(), "{text:?}");
        }
    }
}

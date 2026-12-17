//! The service as an agent of launchd.

use std::path::Path;

use anyhow::Context;
use gage_connect::connection;

use super::{State, variables};
pub use crate::launchd::is_available;
use crate::launchd::{Agent, Spec};

const AGENT: Agent = Agent("io.gage.connect");

pub fn state() -> anyhow::Result<State> {
    AGENT.state()
}

/// Install the service for the program at `program`, in place of an earlier
/// one, and have it run now and from each login on.
pub fn install(program: &Path) -> anyhow::Result<()> {
    let program = program
        .to_str()
        .with_context(|| format!("{} is not UTF-8", program.display()))?;
    AGENT
        .install(&Spec {
            command: [program, "run", "--service"].map(str::to_string).to_vec(),
            variables: variables(),
            restarts: true,
            is_background: true,
            log: Some(connection::path().with_file_name("connect.log")),
        })
        .context("installing the service")
}

pub fn start() -> anyhow::Result<()> {
    AGENT.start().context("starting the service")
}

/// Stop the service until the next login.
pub fn stop() -> anyhow::Result<()> {
    AGENT.stop().context("stopping the service")
}

/// Stop and remove the service. Returns whether there was one.
pub fn uninstall() -> anyhow::Result<bool> {
    AGENT.uninstall().context("removing the service")
}

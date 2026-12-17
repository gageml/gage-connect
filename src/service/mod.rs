//! The background service: the `run` command, kept running by the service
//! manager of the operating system for this user alone. That is systemd on
//! Linux and launchd on macOS.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

use std::env;

#[cfg(target_os = "linux")]
pub use linux::{install, is_available, start, state, stop, uninstall};
#[cfg(target_os = "macos")]
pub use macos::{install, is_available, start, state, stop, uninstall};

/// What the user can have set to say where things are. The service manager
/// does not run the user's shell, so the service is given what is set now.
const VARIABLES: [&str; 5] = [
    "GAGE_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "PI_CODING_AGENT_DIR",
    "XDG_DATA_HOME",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    NotInstalled,
    Stopped,
    Running,
}

/// Those of the variables that are set, with their values.
pub fn variables() -> Vec<(&'static str, String)> {
    VARIABLES
        .iter()
        .filter_map(|name| Some((*name, env::var(name).ok().filter(|v| !v.is_empty())?)))
        .collect()
}

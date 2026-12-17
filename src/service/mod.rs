//! The background service: the `run` command, kept running for this user
//! alone by what the operating system has for that. It is systemd on Linux,
//! launchd on macOS, and Task Scheduler on Windows, whose services are for
//! the whole computer and need an administrator.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::env;

#[cfg(target_os = "linux")]
pub use linux::{install, is_available, start, state, stop, uninstall};
#[cfg(target_os = "macos")]
pub use macos::{install, is_available, start, state, stop, uninstall};
#[cfg(windows)]
pub use windows::{install, is_available, start, state, stop, uninstall};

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

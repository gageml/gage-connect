//! The applet in the system tray, or in the menu bar of macOS. It is a program
//! of its own beside this one, and is started at login.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use gage_connect::state;

#[cfg(target_os = "linux")]
pub use linux::{PLACE, install, is_installed, uninstall};
#[cfg(target_os = "macos")]
pub use macos::{PLACE, install, is_installed, uninstall};
#[cfg(windows)]
pub use windows::{PLACE, install, is_installed, uninstall};

#[cfg(target_os = "linux")]
use linux::ask_to_end;
#[cfg(target_os = "macos")]
use macos::ask_to_end;
#[cfg(windows)]
use windows::ask_to_end;

pub const PROGRAM: &str = if cfg!(windows) {
    "gage-tray.exe"
} else {
    "gage-tray"
};

/// Whether the applet can be shown: the program is there, and the desktop
/// says that it has a place for it.
pub fn is_available() -> bool {
    let Ok(program) = program() else { return false };
    program.is_file()
        && Command::new(program)
            .arg("--check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}

/// End the applet that is shown, if there is one.
pub fn stop() -> anyhow::Result<()> {
    let Some(pid) = state::applet_pid().context("looking for the applet")? else {
        return Ok(());
    };
    ask_to_end(pid).context("ending the applet")?;
    // The next one needs the lock.
    for _ in 0..50 {
        if state::applet_pid()
            .context("looking for the applet")?
            .is_none()
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!("the applet did not end")
}

/// The program, which is installed with this one.
pub fn program() -> anyhow::Result<PathBuf> {
    let connect = env::current_exe().context("finding this program")?;
    Ok(connect.with_file_name(PROGRAM))
}

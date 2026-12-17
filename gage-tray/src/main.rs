//! The Gage applet: an icon in the system tray, or in the menu bar of
//! macOS, that says how the copying of sessions stands, with a menu to manage
//! it.
//!
//! The copying itself is the work of the `gage-connect` service. The applet
//! reads what that says of itself from a file, and runs commands of
//! `gage-connect` for what the user chooses.

// Windows would open a console window for it.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod applet;
#[cfg(windows)]
mod copier;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod system;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod view;

use std::process::ExitCode;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    #[cfg(windows)]
    let first = set_variables(first, args);
    match first.as_deref() {
        None => exit_code(applet::run()),
        #[cfg(windows)]
        Some("--service") => exit_code(copier::run()),
        Some("--version") => {
            println!("gage-tray {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--check") => match system::has_tray() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::from(NO_TRAY),
            Err(e) => {
                eprintln!("{e:#}");
                ExitCode::from(NO_TRAY)
            }
        },
        Some(other) => {
            eprintln!("unknown argument {other:?}. There are --check and --version");
            ExitCode::FAILURE
        }
    }
}

/// Set the variables that come first in the arguments, as `--set NAME=VALUE`.
/// They are those of the user's shell, which Windows does not give to what it
/// starts. Returns the argument that follows them.
#[cfg(windows)]
fn set_variables(
    mut first: Option<String>,
    mut rest: impl Iterator<Item = String>,
) -> Option<String> {
    while first.as_deref() == Some("--set") {
        if let Some((name, value)) = rest.next()?.split_once('=') {
            // SAFETY: no other thread was started yet
            unsafe { std::env::set_var(name, value) };
        }
        first = rest.next();
    }
    first
}

/// The exit code of `--check` when the desktop has no place for the icon.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
const NO_TRAY: u8 = 2;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn exit_code(result: anyhow::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn main() -> ExitCode {
    eprintln!("the applet is not for this system so far");
    ExitCode::FAILURE
}

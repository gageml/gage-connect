//! The Gage applet: an icon in the system tray, or in the menu bar of
//! macOS, that says how the copying of sessions stands, with a menu to manage
//! it.
//!
//! The copying itself is the work of the `gage-connect` service. The applet
//! reads what that says of itself from a file, and runs commands of
//! `gage-connect` for what the user chooses.

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod applet;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod system;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod view;

use std::process::ExitCode;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        None => exit_code(applet::run()),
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

/// The exit code of `--check` when the desktop has no place for the icon.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const NO_TRAY: u8 = 2;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exit_code(result: anyhow::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() -> ExitCode {
    eprintln!("the applet is for Linux and macOS alone so far");
    ExitCode::FAILURE
}

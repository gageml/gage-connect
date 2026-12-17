//! The Gage applet: an icon in the system tray that says how the copying of
//! sessions stands, with a menu to manage it.
//!
//! The copying itself is the work of the `gage-connect` service. The applet
//! reads what that says of itself from a file, and runs commands of
//! `gage-connect` for what the user chooses.

#[cfg(target_os = "linux")]
mod applet;
#[cfg(target_os = "linux")]
mod view;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    applet::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("the applet is for Linux alone so far");
    std::process::ExitCode::FAILURE
}

//! Windows.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr;
use std::thread;

use anyhow::Context;
use gage_connect::browser;
use gage_connect::ending::Ending;
use tray_icon::{Icon, TrayIconBuilder};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows_sys::w;

use super::event_loop;
use crate::applet;

/// The program that does the work, beside this one.
pub const CONNECT: &str = "gage-connect.exe";

pub const ICON: &[u8] = include_bytes!("../../../assets/gage.png");

pub fn with_icon(builder: TrayIconBuilder, icon: Icon) -> TrayIconBuilder {
    builder.with_icon(icon)
}

/// Whether there is a taskbar, which has the system tray. There is none for
/// a user who is logged in over SSH alone.
pub fn has_tray() -> anyhow::Result<bool> {
    // SAFETY: the class ends with a zero, and the title may be null
    let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), ptr::null()) };
    Ok(!taskbar.is_null())
}

/// Show the applet until it ends, and with it the process.
pub fn run() -> anyhow::Result<()> {
    let events = event_loop::new();
    let ending = Ending::of_this_process().context("preparing to be ended")?;
    let proxy = events.create_proxy();
    // It ends through the loop, which removes the icon. Otherwise that would
    // stay in sight until the pointer is on it.
    thread::spawn(move || {
        if ending.wait().is_ok() {
            // Fails only when the applet ends.
            drop(proxy.send_event(applet::END.to_string()));
        }
    });
    event_loop::run(events)
}

/// A command whose program gets no console window.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn open_url(url: &str) -> anyhow::Result<()> {
    Ok(browser::open(url)?)
}

/// Windows has dialogs of its own.
pub fn has_dialogs() -> bool {
    true
}

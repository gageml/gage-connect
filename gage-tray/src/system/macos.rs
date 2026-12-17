//! macOS, where the icon is in the menu bar.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, bail};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::{Icon, TrayIconBuilder};

use super::event_loop;

/// The program that does the work, beside this one.
pub const CONNECT: &str = "gage-connect";

/// The letter alone
pub const ICON: &[u8] = include_bytes!("../../../assets/gage-menu-bar.png");

/// macOS draws the icon dark or light, as the menu bar needs. A title would
/// be text beside it.
pub fn with_icon(builder: TrayIconBuilder, icon: Icon) -> TrayIconBuilder {
    builder.with_icon_templated(icon)
}

/// There is always a menu bar. Whether the user is there to see it is what
/// launchd knows.
pub fn has_tray() -> anyhow::Result<bool> {
    Ok(true)
}

/// Show the applet until it ends, which ends the process.
pub fn run() -> anyhow::Result<()> {
    let mut events = event_loop::new();
    // Neither an icon in the Dock nor a menu of its own
    events.set_activation_policy(ActivationPolicy::Accessory);
    event_loop::run(events)
}

pub fn command(program: &Path) -> Command {
    Command::new(program)
}

pub fn open_url(url: &str) -> anyhow::Result<()> {
    let status = Command::new("open")
        .arg(url)
        .status()
        .context("running open")?;
    if !status.success() {
        bail!("the browser did not open");
    }
    Ok(())
}

pub fn has_dialogs() -> bool {
    true
}

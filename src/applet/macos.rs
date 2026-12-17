//! The icon in the menu bar of macOS.
//!
//! macOS names what a program shows by the application that the program is
//! in, and a user looks for programs among the applications. So the icon is a
//! small application of its own, which this puts together. An agent of
//! launchd starts it at login, as it does the service.

use std::env;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use anyhow::{Context, bail};

use super::program;
use crate::launchd::{self, Agent, Spec};
use crate::service;

const AGENT: Agent = Agent("io.gage.menu-bar");

/// What the application is called by macOS. It is not shown.
const IDENTIFIER: &str = "io.gage.app";

/// What users of the system call the place of the icon.
pub const PLACE: &str = "menu bar";

const ICON: &[u8] = include_bytes!("../../assets/gage.icns");

/// Whether the icon starts at login.
pub fn is_installed() -> bool {
    AGENT.is_installed()
}

/// Add Gage to the applications and to what starts at login, and show the
/// icon now.
pub fn install() -> anyhow::Result<()> {
    AGENT.stop().context("ending the icon")?;
    super::stop()?;
    let program = make_application()?;
    let program = program
        .to_str()
        .with_context(|| format!("{} is not UTF-8", program.display()))?;
    AGENT
        .install(&Spec {
            command: vec![program.to_string()],
            variables: service::variables(),
            restarts: false,
            is_background: false,
            log: None,
        })
        .context("starting the icon")
}

/// End the icon and remove it and the application. Returns whether it was
/// there.
pub fn uninstall() -> anyhow::Result<bool> {
    let was_installed = AGENT.uninstall().context("removing the icon")?;
    super::stop()?;
    remove_application()?;
    Ok(was_installed)
}

/// Ask the process with this pid to end.
pub fn ask_to_end(pid: i32) -> io::Result<()> {
    // SAFETY: kill has no memory effects. The icon holds the lock that its
    // pid is in, so the pid is its own.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The user's own applications, which need no administrator.
fn application() -> anyhow::Result<PathBuf> {
    let home = env::home_dir().context("finding the home directory")?;
    Ok(home.join("Applications/Gage Connect.app"))
}

/// Put the application together, in place of an earlier one. Returns the
/// program in it.
fn make_application() -> anyhow::Result<PathBuf> {
    let application = application()?;
    let is_other = application.exists() && !is_ours()?;
    if is_other {
        bail!("{} is another program", application.display());
    }
    remove_application()?;
    let contents = application.join("Contents");
    let making = || format!("making {}", application.display());
    let (programs, resources) = (contents.join("MacOS"), contents.join("Resources"));
    for dir in [&programs, &resources] {
        fs::create_dir_all(dir).with_context(making)?;
    }
    fs::write(contents.join("Info.plist"), info()).with_context(making)?;
    fs::write(resources.join("gage.icns"), ICON).with_context(making)?;
    // macOS finds the application of a program by where the program is, so a
    // link to it would not do.
    let shown = programs.join("Gage Connect");
    fs::copy(program()?, &shown).with_context(making)?;
    // The icon looks for this beside it.
    let connect = env::current_exe().context("finding this program")?;
    symlink(connect, programs.join(env!("CARGO_PKG_NAME"))).with_context(making)?;
    Ok(shown)
}

/// Whether the application is the one that this makes.
fn is_ours() -> anyhow::Result<bool> {
    let info = application()?.join("Contents/Info.plist");
    match fs::read_to_string(&info) {
        Ok(text) => Ok(text.contains(&format!("<string>{IDENTIFIER}</string>"))),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => Ok(false),
        Err(e) => Err(e).with_context(|| format!("reading {}", info.display())),
    }
}

fn remove_application() -> anyhow::Result<()> {
    let application = application()?;
    if !is_ours()? {
        return Ok(());
    }
    fs::remove_dir_all(&application).with_context(|| format!("removing {}", application.display()))
}

/// The properties of the application. It has no icon in the Dock. The
/// variables are for when the user opens it, since launchd gives them only
/// to what it starts itself.
fn info() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>{IDENTIFIER}</string>
  <key>CFBundleName</key>
  <string>Gage Connect</string>
  <key>CFBundleExecutable</key>
  <string>Gage Connect</string>
  <key>CFBundleIconFile</key>
  <string>gage</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>{version}</string>
  <key>CFBundleVersion</key>
  <string>{version}</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>LSEnvironment</key>
  <dict>
{variables}  </dict>
</dict>
</plist>
"#,
        version = env!("CARGO_PKG_VERSION"),
        variables = launchd::variables(&service::variables()),
    )
}

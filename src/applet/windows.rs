//! The applet on Windows. It is in the Start menu, and in what the user
//! manages as Startup in Settings.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::Context;
use auto_launch::{AutoLaunch, WindowsEnableMode};
use gage_connect::ending;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};

use super::{program, stop};
use crate::service;
use crate::windows_user;

/// What users of the system call the place of the icon.
pub const PLACE: &str = "system tray";

/// What Windows shows it as.
const NAME: &str = "Gage Connect";

/// Whether the applet starts at logon. The user can turn that off in
/// Settings, and it is installed all the same.
pub fn is_installed() -> bool {
    shortcut().is_ok_and(|path| path.exists())
}

/// Add the applet to the Start menu and to what starts at logon, and show
/// it now.
pub fn install() -> anyhow::Result<()> {
    autostart()?
        .enable()
        .context("having the applet start at logon")?;
    add_shortcut()?;
    stop()?;
    start()
}

/// Show the applet. Its program has no console, so it is apart from this
/// one.
pub fn start() -> anyhow::Result<()> {
    Command::new(program()?)
        .args(arguments())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("starting the applet")?;
    Ok(())
}

pub fn ask_to_end(pid: i32) -> io::Result<()> {
    ending::ask(pid.unsigned_abs()).map(|_| ())
}

/// End the applet and remove it from the desktop. Returns whether it was
/// there.
pub fn uninstall() -> anyhow::Result<bool> {
    let was_installed = is_installed();
    stop()?;
    let autostart = autostart()?;
    if autostart.is_enabled().context("looking at Startup")? {
        autostart.disable().context("removing it from Startup")?;
    }
    let shortcut = shortcut()?;
    match fs::remove_file(&shortcut) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", shortcut.display()))
        }
        _ => Ok(was_installed),
    }
}

fn arguments() -> Vec<String> {
    windows_user::set_arguments(&service::variables())
}

fn autostart() -> anyhow::Result<AutoLaunch> {
    let program = program()?;
    let program = program
        .to_str()
        .with_context(|| format!("{} is not UTF-8", program.display()))?;
    Ok(AutoLaunch::new(
        NAME,
        program,
        WindowsEnableMode::CurrentUser,
        &arguments(),
    ))
}

fn shortcut() -> anyhow::Result<PathBuf> {
    let data = env::var_os("APPDATA").context("APPDATA is not set")?;
    let menu = PathBuf::from(data).join(r"Microsoft\Windows\Start Menu\Programs");
    Ok(menu.join(format!("{NAME}.lnk")))
}

fn add_shortcut() -> anyhow::Result<()> {
    let path = shortcut()?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let program = HSTRING::from(program()?.as_path());
    let arguments = HSTRING::from(windows_user::command_line(&arguments()));
    // SAFETY: the strings are valid for the length of each call. This thread
    // keeps COM until it ends.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED);
        if initialized != RPC_E_CHANGED_MODE {
            initialized.ok().context("starting COM")?;
        }
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .context("making a shortcut")?;
        link.SetPath(&program).context("making a shortcut")?;
        link.SetArguments(&arguments).context("making a shortcut")?;
        link.SetDescription(&HSTRING::from("Search your coding agent sessions"))
            .context("making a shortcut")?;
        link.cast::<IPersistFile>()
            .context("making a shortcut")?
            .Save(&HSTRING::from(path.as_path()), true)
            .with_context(|| format!("writing {}", path.display()))
    }
}

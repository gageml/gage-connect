//! The desktops of Linux. The icon is shown over D-Bus by a thread of its
//! own, so this has no event loop of a desktop.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};

use anyhow::{Context, bail};
use tray_icon::{Icon, MouseButton, NativeIcon, TrayIconBuilder, TrayIconEvent};

use crate::applet::{Applet, LOOK, Next, STATUS};

/// The program that does the work, beside this one.
pub const CONNECT: &str = "gage-connect";

pub const ICON: &[u8] = include_bytes!("../../../assets/gage.png");

pub fn with_icon(builder: TrayIconBuilder, icon: Icon) -> TrayIconBuilder {
    let builder = builder.with_title("Gage Connect");
    if is_icon_installed() {
        builder.with_native_icon(NativeIcon::from_name(SYMBOLIC))
    } else {
        builder.with_icon(icon)
    }
}

/// The icon by its name in the icon theme, which a desktop gives the color
/// of its other icons.
const SYMBOLIC: &str = "gage-symbolic";

/// Whether setup put the icon where a desktop looks for it. A desktop shows
/// nothing for a name that it does not find.
fn is_icon_installed() -> bool {
    let data = match env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => match env::home_dir() {
            Some(home) => home.join(".local/share"),
            None => return false,
        },
    };
    data.join(format!("icons/hicolor/symbolic/apps/{SYMBOLIC}.svg"))
        .is_file()
}

/// Whether the desktop has a system tray. Every desktop that shows icons of
/// the StatusNotifierItem kind says so at the same address, so there is no
/// need to know which desktop it is.
pub fn has_tray() -> anyhow::Result<bool> {
    pollster::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .context("connecting to D-Bus")?;
        let watcher = zbus::Proxy::new(
            &connection,
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
        )
        .await
        .context("asking for the system tray")?;
        watcher
            .get_property("IsStatusNotifierHostRegistered")
            .await
            .context("there is no system tray")
    })
}

/// Show the applet until it ends.
pub fn run() -> anyhow::Result<()> {
    let (send, chosen) = mpsc::channel();
    // The desktop opens the menu on a right click, and leaves a left click
    // to the program.
    let clicked = send.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            ..
        } = event
        {
            // Fails only when the applet ends.
            drop(clicked.send(STATUS.to_string()));
        }
    }));
    let mut applet = Applet::show(move |id| {
        // Fails only when the applet ends.
        drop(send.send(id));
    })?;
    loop {
        match chosen.recv_timeout(LOOK) {
            Ok(id) => {
                if applet.choose(id)? == Next::End {
                    return Ok(());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("the menu ended"),
        }
        applet.tick()?;
    }
}

pub fn command(program: &Path) -> Command {
    Command::new(program)
}

pub fn open_url(url: &str) -> anyhow::Result<()> {
    let status = Command::new("xdg-open").arg(url).status()?;
    if !status.success() {
        bail!("the browser did not open");
    }
    Ok(())
}

/// The program that shows dialogs. Most desktops have it.
const DIALOGS: &str = "zenity";

pub fn has_dialogs() -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(DIALOGS).is_file()))
}

//! The icon, its menu, and the commands.

use std::env;
use std::io;
use std::process::{self, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use chrono::Utc;
use gage_connect::connection::{self, Connection};
use gage_connect::state::{self, Activity};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::view::{Command, View};

/// The exit code of `--check` when the desktop has no place for the icon.
const NO_TRAY: u8 = 2;

/// How often it is looked how the copying stands.
const LOOK: Duration = Duration::from_secs(1);

const ICON: &[u8] = include_bytes!("../../assets/gage.png");

pub fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        None => {}
        Some("--version") => {
            println!("gage-tray {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--check") => {
            return match has_tray() {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::from(NO_TRAY),
                Err(e) => {
                    eprintln!("{e:#}");
                    ExitCode::from(NO_TRAY)
                }
            };
        }
        Some(other) => {
            eprintln!("unknown argument {other:?}. There are --check and --version");
            return ExitCode::from(1);
        }
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the desktop has a system tray. Every desktop that shows icons of
/// the StatusNotifierItem kind says so at the same address, so there is no
/// need to know which desktop it is.
fn has_tray() -> anyhow::Result<bool> {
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

fn run() -> anyhow::Result<()> {
    let Some(_lock) = state::lock_applet().context("looking for another applet")? else {
        // As when the user opens Gage from the applications.
        return open();
    };
    // The user opened Gage, so it should run. This fails when it is not
    // installed as a service, and the menu then says that it does not run.
    if let Err(e) = connect(&["start"]) {
        eprintln!("{e:#}");
    }
    let (send, events) = mpsc::channel();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        // Fails only when the applet ends.
        drop(send.send(event.id.0));
    })));
    let mut shown = view();
    let mut items = Items::new(&shown)?;
    let tray = tray(&shown, &items)?;
    loop {
        match events.recv_timeout(LOOK) {
            Ok(id) if id == QUIT => {
                connect(&["stop-service"])?;
                return Ok(());
            }
            // A dialog or a login takes long, and the icon must go on.
            Ok(id) => drop(thread::spawn(move || {
                if let Err(e) = choose(&id) {
                    show_error(&format!("{e:#}"));
                }
            })),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("the menu ended"),
        }
        let now = view();
        if now == shown {
            continue;
        }
        if now.has_items_of(&shown) {
            items.set(&now);
        } else {
            items = Items::new(&now)?;
            tray.set_menu(Some(Box::new(items.menu.clone())));
        }
        tray.set_tooltip(Some(&now.status))
            .context("changing the icon")?;
        shown = now;
    }
}

/// What is to be shown now. A file that cannot be read is as good as none.
fn view() -> View {
    let activity = Activity::load().ok().flatten();
    let login = Connection::load(&connection::path()).ok().flatten();
    let login = login.as_ref().map(|c| c.login.as_str());
    View::new(activity.as_ref(), login, Utc::now().timestamp())
}

fn tray(view: &View, items: &Items) -> anyhow::Result<TrayIcon> {
    TrayIconBuilder::new()
        .with_id("gage")
        .with_title("Gage")
        .with_tooltip(&view.status)
        .with_icon(icon()?)
        .with_menu(Box::new(items.menu.clone()))
        .build()
        .context("adding the icon to the system tray")
}

fn icon() -> anyhow::Result<Icon> {
    let mut reader = png::Decoder::new(io::Cursor::new(ICON))
        .read_info()
        .context("reading the icon")?;
    let size = reader
        .output_buffer_size()
        .context("the icon is too large")?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).context("reading the icon")?;
    pixels.truncate(info.buffer_size());
    Icon::from_rgba(pixels, info.width, info.height).context("making the icon")
}

const OPEN: &str = "open";
const MAIN: &str = "main";
const DELETE: &str = "delete";
const QUIT: &str = "quit";
/// What the id of a choice of history starts with.
const HISTORY: &str = "history ";
/// What the id of an agent starts with.
const AGENT: &str = "agent ";

struct Items {
    menu: Menu,
    status: MenuItem,
    account: MenuItem,
    main: MenuItem,
    history: Submenu,
}

impl Items {
    fn new(view: &View) -> anyhow::Result<Self> {
        let status = MenuItem::new(&view.status, false, None);
        let account = MenuItem::new(&view.account, false, None);
        let main = MenuItem::with_id(MAIN, view.main.0, true, None);
        let history = Submenu::new(&view.history, !view.further.is_empty());
        for (label, argument) in &view.further {
            let id = format!("{HISTORY}{argument}");
            history.append(&MenuItem::with_id(id, label, true, None))?;
        }
        let agents = Submenu::new("Agents", !view.agents.is_empty());
        // One has to stay, since none would mean all.
        let chosen = view.agents.iter().filter(|(_, _, chosen)| *chosen).count();
        for (name, label, is_chosen) in &view.agents {
            let id = format!("{AGENT}{name}");
            let can_change = !(*is_chosen && chosen == 1);
            agents.append(&CheckMenuItem::with_id(
                id, label, can_change, *is_chosen, None,
            ))?;
        }
        let menu = Menu::new();
        menu.append_items(&[
            &status,
            &account,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(OPEN, "Open Gage", true, None),
            &main,
            &PredefinedMenuItem::separator(),
            &history,
            &agents,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(DELETE, "Delete My Data from Gage…", true, None),
            &MenuItem::with_id(QUIT, "Quit Gage", true, None),
        ])
        .context("making the menu")?;
        Ok(Self {
            menu,
            status,
            account,
            main,
            history,
        })
    }

    fn set(&self, view: &View) {
        self.status.set_text(&view.status);
        self.account.set_text(&view.account);
        self.main.set_text(view.main.0);
        self.history.set_text(&view.history);
    }
}

/// Do what the item with this id is for.
fn choose(id: &str) -> anyhow::Result<()> {
    if let Some(argument) = id.strip_prefix(HISTORY) {
        return connect(&["history", argument]);
    }
    if let Some(name) = id.strip_prefix(AGENT) {
        return toggle(name);
    }
    match id {
        OPEN => open(),
        DELETE => delete(),
        MAIN => match view().main.1 {
            Command::Pause => connect(&["pause"]),
            Command::Resume => connect(&["resume"]),
            Command::Start => connect(&["start"]),
            Command::SignIn => connect(&["auth", "login"]),
        },
        _ => Ok(()),
    }
}

fn toggle(name: &str) -> anyhow::Result<()> {
    let names: Vec<String> = view()
        .agents
        .into_iter()
        .filter(|(agent, _, is_chosen)| (agent == name) != *is_chosen)
        .map(|(agent, _, _)| agent)
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let mut arguments = vec!["sources"];
    arguments.extend(names.iter().map(String::as_str));
    connect(&arguments)
}

/// The program that shows dialogs. Most desktops have it.
const DIALOGS: &str = "zenity";

fn has_dialogs() -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(DIALOGS).is_file()))
}

fn delete() -> anyhow::Result<()> {
    if !has_dialogs() {
        // The page has the same choice, and asks too.
        return open();
    }
    let delete = "Delete";
    let answer = MessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title("Delete your data from Gage?")
        .set_description(
            "This deletes the sessions that were copied from all of your computers. \
             It cannot be undone.\n\n\
             The sessions on your computers are not touched. Copying pauses until you resume it.",
        )
        .set_buttons(MessageButtons::OkCancelCustom(
            delete.to_string(),
            "Cancel".to_string(),
        ))
        .show();
    let is_agreed = match answer {
        MessageDialogResult::Custom(answer) => answer == delete,
        MessageDialogResult::Ok => true,
        _ => false,
    };
    if is_agreed {
        connect(&["delete", "--yes"])?;
    }
    Ok(())
}

/// Open the user's page in the browser.
fn open() -> anyhow::Result<()> {
    let connection = Connection::load(&connection::path())
        .context("reading the connection record")?
        .context("Gage is not set up. In a terminal, run: gage-connect init")?;
    let server = connection
        .server
        .unwrap_or_else(|| "https://gage.io".to_string());
    let url = format!("{server}/{}", connection.login);
    let status = process::Command::new("xdg-open")
        .arg(url)
        .status()
        .context("opening the browser")?;
    if !status.success() {
        bail!("the browser did not open");
    }
    Ok(())
}

/// Run a command of `gage-connect`, which is installed beside this program.
fn connect(arguments: &[&str]) -> anyhow::Result<()> {
    let program = env::current_exe()
        .context("finding this program")?
        .with_file_name("gage-connect");
    let output = process::Command::new(&program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {}", program.display()))?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

fn show_error(text: &str) {
    eprintln!("{text}");
    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title("Gage")
        .set_description(text)
        .show();
}

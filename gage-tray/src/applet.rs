//! The icon, its menu, and the commands, which are the same on every system.

use std::env;
use std::io;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use chrono::Utc;
use gage_connect::connection::{self, Connection};
use gage_connect::state::{self, Activity};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::system;
use crate::view::{Command, View};

/// How often it is looked how the copying stands.
pub const LOOK: Duration = Duration::from_secs(1);

/// The icon with its menu, as it is shown.
pub struct Applet {
    tray: TrayIcon,
    items: Items,
    shown: View,
}

/// Whether the applet goes on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    GoOn,
    End,
}

impl Applet {
    /// Show the icon. On macOS this has to be on the main thread, once its
    /// event loop runs.
    ///
    /// `send` is given the id of each item that the user chooses, on some
    /// thread. The event loop then calls `choose` with it.
    pub fn show(send: impl Fn(String) + Send + Sync + 'static) -> anyhow::Result<Self> {
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| send(event.id.0))));
        let shown = view();
        let items = Items::new(&shown)?;
        let tray = tray(&shown, &items)?;
        Ok(Self { tray, items, shown })
    }

    /// Show what has changed. The event loop calls this every `LOOK`.
    pub fn tick(&mut self) -> anyhow::Result<()> {
        let now = view();
        if now == self.shown {
            return Ok(());
        }
        if now.has_items_of(&self.shown) {
            self.items.set(&now);
        } else {
            self.items = Items::new(&now)?;
            self.tray.set_menu(Some(Box::new(self.items.menu.clone())));
        }
        self.tray
            .set_tooltip(Some(&now.status))
            .context("changing the icon")?;
        self.shown = now;
        Ok(())
    }

    /// Do what the item with this id is for.
    pub fn choose(&self, id: String) -> anyhow::Result<Next> {
        if id == END {
            return Ok(Next::End);
        }
        if id == QUIT {
            connect(&["stop-service"])?;
            return Ok(Next::End);
        }
        // A dialog or a login takes long, and the icon must go on.
        thread::spawn(move || {
            if let Err(e) = choose(&id) {
                show_error(&format!("{e:#}"));
            }
        });
        Ok(Next::GoOn)
    }
}

/// Show the applet until the user quits it.
pub fn run() -> anyhow::Result<()> {
    let Some(_lock) = state::lock_applet().context("looking for another applet")? else {
        // As when the user opens Gage from the applications.
        return open();
    };
    // The user opened Gage, so it should run. This fails when it is not
    // installed as a service, and the menu then says that it does not run.
    if let Err(e) = connect(&["start"]) {
        eprintln!("{e:#}");
    }
    system::run()
}

/// What is to be shown now. A file that cannot be read is as good as none.
fn view() -> View {
    let activity = Activity::load().ok().flatten();
    let connection = Connection::load(&connection::path()).ok().flatten();
    let login = connection.as_ref().map(|c| c.login.as_str());
    let server = connection.as_ref().map_or(DEFAULT_SERVER, server);
    View::new(activity.as_ref(), login, server, Utc::now().timestamp())
}

/// The server of a record that has none.
const DEFAULT_SERVER: &str = "https://gage.io";

fn server(connection: &Connection) -> &str {
    connection.server.as_deref().unwrap_or(DEFAULT_SERVER)
}

fn tray(view: &View, items: &Items) -> anyhow::Result<TrayIcon> {
    let builder = TrayIconBuilder::new()
        .with_id("gage")
        .with_tooltip(&view.status)
        .with_menu(Box::new(items.menu.clone()));
    let builder = system::with_icon(builder, icon()?);
    builder.build().context("showing the icon")
}

fn icon() -> anyhow::Result<Icon> {
    let mut reader = png::Decoder::new(io::Cursor::new(system::ICON))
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

/// What another program of Gage has the event loop give, for the applet
/// alone to end.
pub const END: &str = "end";

const OPEN: &str = "open";
const MAIN: &str = "main";
const LOG_OUT: &str = "log out";
const DELETE: &str = "delete";
const QUIT: &str = "quit";
/// What the id of a choice of history starts with.
const HISTORY: &str = "history ";
/// What the id of an agent starts with.
const AGENT: &str = "agent ";

/// What a click on the icon has the event loop give, on a system where a
/// click does not open the menu.
pub const STATUS: &str = "status";

struct Items {
    menu: Menu,
    status: MenuItem,
    account: MenuItem,
    open: MenuItem,
    main: MenuItem,
    history: Submenu,
}

impl Items {
    fn new(view: &View) -> anyhow::Result<Self> {
        let status = MenuItem::new(&view.status, false, None);
        let account = MenuItem::new(&view.account, false, None);
        let open = MenuItem::with_id(OPEN, &view.open, true, None);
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
            &open,
            &main,
            &PredefinedMenuItem::separator(),
            &history,
            &agents,
            &PredefinedMenuItem::separator(),
        ])
        .context("making the menu")?;
        if view.is_logged_in {
            menu.append(&MenuItem::with_id(LOG_OUT, "Log Out", true, None))
                .context("making the menu")?;
        }
        menu.append_items(&[
            &MenuItem::with_id(DELETE, "Delete My Data from Gage…", true, None),
            &MenuItem::with_id(QUIT, "Quit Gage", true, None),
        ])
        .context("making the menu")?;
        Ok(Self {
            menu,
            status,
            account,
            open,
            main,
            history,
        })
    }

    fn set(&self, view: &View) {
        self.status.set_text(&view.status);
        self.account.set_text(&view.account);
        self.open.set_text(&view.open);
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
        STATUS => show_status(),
        OPEN => open(),
        LOG_OUT => connect(&["auth", "logout"]),
        DELETE => delete(),
        MAIN => match view().main.1 {
            Command::Pause => connect(&["pause"]),
            Command::Resume => connect(&["resume"]),
            Command::Start => connect(&["start"]),
            Command::LogIn => connect(&["auth", "login"]),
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

fn delete() -> anyhow::Result<()> {
    if !system::has_dialogs() {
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

/// Whether the status is being looked up or shown.
static IS_STATUS_SHOWN: AtomicBool = AtomicBool::new(false);

/// Show what `gage-connect status` says. A click while it is shown does
/// nothing more.
fn show_status() -> anyhow::Result<()> {
    if !system::has_dialogs() {
        return open();
    }
    if IS_STATUS_SHOWN.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    let status = output_of(&["status"]);
    if let Ok(status) = &status {
        MessageDialog::new()
            .set_level(MessageLevel::Info)
            .set_title("Gage Connect")
            .set_description(status.trim_end())
            .show();
    }
    IS_STATUS_SHOWN.store(false, Ordering::Relaxed);
    status.map(|_| ())
}

/// Open the user's page in the browser.
fn open() -> anyhow::Result<()> {
    let connection = Connection::load(&connection::path())
        .context("reading the connection record")?
        .context("Gage is not set up. In a terminal, run: gage-connect init")?;
    let url = format!("{}/{}", server(&connection), connection.login);
    system::open_url(&url).context("opening the browser")
}

/// Run a command of `gage-connect`, which is installed beside this program.
fn connect(arguments: &[&str]) -> anyhow::Result<()> {
    output_of(arguments).map(|_| ())
}

/// What a command of `gage-connect` prints.
fn output_of(arguments: &[&str]) -> anyhow::Result<String> {
    let program = env::current_exe()
        .context("finding this program")?
        .with_file_name(system::CONNECT);
    let output = system::command(&program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {}", program.display()))?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn show_error(text: &str) {
    eprintln!("{text}");
    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title("Gage Connect")
        .set_description(text)
        .show();
}

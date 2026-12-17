//! The `run` command: keeping the server up to date with the sessions
//! on this computer until the program is stopped.
//!
//! The sources are looked through every few seconds. This finds sessions
//! that are files and those in a database in the same way, works on any
//! file system, and needs no list of directories to be notified of. The
//! look at a session that did not change is one `stat`.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, anyhow};
use clap::{Args, value_parser};
use gage_connect::connection;
use gage_connect::state::{Activity, AgentSessions, Control, Phase};

use crate::agent;
use crate::client::Client;
use crate::cmd_auth;
use crate::cmd_sessions::{Found, select, sources_named};
use crate::collect::{self, Source};
use crate::config::{self, Config};
use crate::credential::Credential;
use crate::error::CliError;
use crate::process::{self, Record};
use crate::push::{DELETED, Error, Pushed, Site};
use crate::release;
use crate::screen::Screen;
use crate::stop;
use crate::wire::Held;

#[derive(Args)]
pub struct RunArgs {
    /// Sources to send from, as named by status (default is those chosen in
    /// setup)
    sources: Vec<String>,

    /// Send only sessions modified within the last N days
    #[arg(short, long, value_name = "N")]
    days: Option<u32>,

    /// Seconds between looks for changes
    #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_INTERVAL,
          value_parser = value_parser!(u64).range(1..))]
    interval: u64,

    /// Run as the background service does
    #[arg(long, hide = true)]
    service: bool,
}

const DEFAULT_INTERVAL: u64 = 5;

impl Default for RunArgs {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            days: None,
            interval: DEFAULT_INTERVAL,
            service: false,
        }
    }
}

/// Copy sessions until the process is stopped. It returns only when that
/// fails.
///
/// As a service it does not fail for what the user can correct, such as a
/// login that has ended. It waits for that, since nobody would start it again.
pub fn run(client: &Client, args: &RunArgs) -> Result<(), CliError> {
    let Some(_lock) = lock(&lock_path())? else {
        return Err(anyhow!("gage-connect is already running").into());
    };
    let screen = Screen::new();
    let stopping = screen.clone();
    stop::on_signal(move || {
        let reporting = REPORTING.lock().unwrap();
        if let Ok(Some(activity)) = Activity::load() {
            let stopped = Activity {
                phase: Phase::Stopped,
                ..activity
            };
            // The process ends either way.
            drop(stopped.save());
        }
        // The copying goes on until the process ends, and must not say
        // anything after this.
        mem::forget(reporting);
        stopping.stop();
    })
    .context("preparing to be stopped")?;
    let mut is_started = false;
    loop {
        let wishes = Wishes::load();
        match copy(client, args, &wishes, &screen, &mut is_started) {
            Ok(()) => {}
            Err(Error::Deleted) => {
                screen.note(DELETED);
                Control::deleted().save().context("pausing")?;
            }
            Err(e) if args.service => {
                let phase = match &e {
                    Error::NotLoggedIn(_) => Phase::SignedOut,
                    e => Phase::Failed {
                        reason: e.to_string(),
                    },
                };
                screen.note(&e.to_string());
                report(client, &wishes, phase)?;
                while Wishes::load() == wishes {
                    thread::sleep(LOOK);
                }
            }
            Err(e) => {
                screen.restore_cursor();
                return Err(anyhow!(e).into());
            }
        }
    }
}

/// What the user decides, in the files of this computer.
#[derive(PartialEq)]
struct Wishes {
    /// The error is kept as text, to tell when it is another one.
    config: Result<Config, String>,
    credential: Result<Option<Credential>, String>,
    control: Control,
}

impl Wishes {
    fn load() -> Self {
        Self {
            config: Config::load(&config::path()).map_err(|e| format!("{e:#}")),
            credential: cmd_auth::load().map_err(|e| format!("{e:#}")),
            control: Control::load().unwrap_or_default(),
        }
    }

    fn is_changed(&self) -> bool {
        let now = Self::load();
        // Which deletion is known is for this program to write.
        let control = Control {
            deletion: self.control.deletion,
            ..now.control.clone()
        };
        now.config != self.config || now.credential != self.credential || control != self.control
    }
}

/// How often it is looked whether the user wants something else.
const LOOK: Duration = Duration::from_secs(1);

/// Wait for this time. Returns early, with true, when the user wants
/// something else than before.
fn wait_for(time: Duration, wishes: &Wishes) -> bool {
    let until = Instant::now() + time;
    loop {
        if wishes.is_changed() {
            return true;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        thread::sleep(left.min(LOOK));
    }
}

/// Held while it is saved how the copying stands.
static REPORTING: Mutex<()> = Mutex::new(());

/// Save how the copying stands, for the applet to show.
fn report(client: &Client, wishes: &Wishes, phase: Phase) -> anyhow::Result<()> {
    let config = wishes.config.clone().unwrap_or_default();
    let activity = Activity {
        phase,
        version: release::INSTALLED.to_string(),
        server: client.server().to_string(),
        site: config.site().unwrap_or_default(),
        agents: agents(&config),
        since: config.connect.since.map(|since| since.timestamp()),
    };
    let _reporting = REPORTING.lock().unwrap();
    activity.save().context("saving how the copying stands")
}

/// The sources that have sessions, chosen or not.
fn agents(config: &Config) -> Vec<AgentSessions> {
    let chosen = config.connect.sources.as_ref();
    collect::known(config)
        .0
        .into_iter()
        .filter_map(|source| {
            let sessions = source.sessions().ok()?.len();
            (sessions > 0).then(|| AgentSessions {
                label: agent::label(&source.name).to_string(),
                is_chosen: chosen.is_none_or(|names| names.contains(&source.name)),
                name: source.name,
                sessions,
            })
        })
        .collect()
}

/// Copy sessions as the user wishes, until the user wishes something else.
fn copy(
    client: &Client,
    args: &RunArgs,
    wishes: &Wishes,
    screen: &Screen,
    is_started: &mut bool,
) -> Result<(), Error> {
    let text = |e: &String| anyhow!("{e}");
    let config = wishes.config.as_ref().map_err(text)?;
    let sources = sources_named(config, &args.sources)?;
    let credential = wishes.credential.as_ref().map_err(text)?;
    let Some(credential) = credential.as_ref() else {
        return Err(Error::NotLoggedIn(client.server().to_string()));
    };
    // The user may have logged in to another server since this started.
    let current = Client::new(&credential.server);
    let client = if args.service { &current } else { client };
    if credential.server != client.server() {
        return Err(Error::NotLoggedIn(client.server().to_string()));
    }
    let site_name = config.site()?;
    Record {
        pid: std::process::id(),
        version: release::INSTALLED.to_string(),
        server: client.server().to_string(),
        site: site_name.clone(),
        sources: sources.iter().map(|s| s.name.clone()).collect(),
        days: args.days,
    }
    .save(&process::record_path())?;
    if !*is_started {
        screen.start();
        *is_started = true;
    }
    if wishes.control.is_paused {
        let phase = if wishes.control.is_deleted {
            Phase::Deleted
        } else {
            Phase::Paused
        };
        report(client, wishes, phase)?;
        screen.note("Copying is paused. To resume, run: gage-connect resume");
        while !wait_for(LOOK, wishes) {}
        return Ok(());
    }
    report(client, wishes, Phase::Starting)?;

    let site = Site::new(
        client,
        &credential.secret,
        &site_name,
        wishes.control.deletion,
    );
    let mut sender = Sender::new(site, &sources, args.days, screen.clone());
    sender.since = config.connect.since.map(SystemTime::from);
    sender.is_interrupted = Box::new(|| wishes.is_changed());
    sender.progress = Box::new(|phase| {
        // It is only shown. The copying itself does not depend on it.
        if let Err(e) = report(client, wishes, phase) {
            screen.note(&format!("{e:#}"));
        }
    });
    let interval = Duration::from_secs(args.interval);
    let mut wait = interval;
    let mut is_away = false;
    loop {
        match sender.pass(SystemTime::now()) {
            Ok(pass) => {
                if is_away {
                    screen.note("The server answers again");
                }
                is_away = false;
                wait = interval;
                keep_deletion(sender.site.deletion())?;
                if pass == Pass::CutShort {
                    if wishes.is_changed() {
                        return Ok(());
                    }
                    continue;
                }
                screen.caught_up();
            }
            Err(Error::Unavailable(e)) => {
                if !is_away {
                    screen.note(&format!("{e:#}. Trying again until it does"));
                }
                is_away = true;
                (sender.progress)(Phase::Offline);
                wait = (wait * 2).min(MAX_WAIT.max(interval));
            }
            Err(e) => return Err(e),
        }
        if wait_for(wait, wishes) {
            return Ok(());
        }
    }
}

/// Remember the deletion that the server said is the last, when none was
/// known. One that comes later then stops the copying.
pub fn keep_deletion(deletion: Option<i64>) -> anyhow::Result<()> {
    let mut control = Control::load().context("reading what is known of deletions")?;
    if control.deletion.is_none() && deletion.is_some() {
        control.deletion = deletion;
        control.save().context("keeping the last deletion")?;
    }
    Ok(())
}

/// The longest wait between attempts to reach a server that is away.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Whether another process is at this command.
pub fn is_running() -> anyhow::Result<bool> {
    Ok(lock(&lock_path())?.is_none())
}

fn lock_path() -> PathBuf {
    connection::path().with_file_name("run.lock")
}

/// Take the lock that one run at a time can have, or `None` when another
/// has it. It is given up when the file is closed, which the end of the process does in any case.
fn lock(path: &Path) -> anyhow::Result<Option<File>> {
    let locking = || format!("locking {}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(locking)?;
    }
    let file = File::create(path).with_context(locking)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e).with_context(locking),
    }
}

/// A session's type and id.
type Key = (&'static str, String);

struct Sender<'a> {
    site: Site<'a>,
    sources: &'a [Source],
    days: Option<u32>,
    /// What the server has, as of `refresh_at` and what was sent since.
    /// Asking for it at each pass would have the server read the
    /// attributes of every session each few seconds.
    held: HashMap<(String, String), Held>,
    /// The time and size of each session that needs nothing until one of
    /// them changes.
    settled: HashMap<Key, (SystemTime, u64)>,
    /// The sessions that failed since what the server has was asked for.
    /// They are passed over until it is asked for again.
    failed: HashSet<Key>,
    /// The last failure logged for each source or session that has not
    /// worked since.
    logged: HashMap<Key, String>,
    screen: Screen,
    /// Sessions that did not change since this time are passed over.
    since: Option<SystemTime>,
    /// Whether to end a pass before it is complete.
    is_interrupted: Box<dyn Fn() -> bool + 'a>,
    /// Is told how the copying stands, when that changes.
    progress: Box<dyn Fn(Phase) + 'a>,
    /// What was told last, and when.
    told: Option<(Phase, Instant)>,
    /// When to ask for what the server has.
    refresh_at: Option<Instant>,
}

/// How a pass over the sessions ended.
#[derive(Debug, PartialEq)]
enum Pass {
    Complete,
    /// It took long, and sessions may have changed since they were listed.
    CutShort,
}

impl<'a> Sender<'a> {
    fn new(site: Site<'a>, sources: &'a [Source], days: Option<u32>, screen: Screen) -> Self {
        Self {
            site,
            sources,
            days,
            held: HashMap::new(),
            settled: HashMap::new(),
            failed: HashSet::new(),
            logged: HashMap::new(),
            screen,
            since: None,
            is_interrupted: Box::new(|| false),
            progress: Box::new(|_| {}),
            told: None,
            refresh_at: Some(Instant::now()),
        }
    }

    /// Send what changed since the last pass, the latest modified first.
    /// What fails for one session is logged. An error is one that stops
    /// all of them.
    fn pass(&mut self, now: SystemTime) -> Result<Pass, Error> {
        if self.refresh_at.is_some_and(|at| at <= Instant::now()) {
            self.refresh()?;
        }
        let started = Instant::now();
        let (changed, total) = self.changed(now);
        let count = changed.len();
        for (i, found) in changed.into_iter().enumerate() {
            // One that failed was passed over, and is not done.
            let left = count - i + self.failed.len();
            let done = total.saturating_sub(left);
            self.screen.progress(done, total);
            self.tell(Phase::Copying { done, total });
            // A first pass can send for hours. Listing the sessions again
            // lets one that is in use go ahead of old ones.
            if started.elapsed() > MAX_PASS || (self.is_interrupted)() {
                return Ok(Pass::CutShort);
            }
            self.push(&found)?;
        }
        self.tell(Phase::UpToDate {
            total,
            failed: self.failed.len(),
        });
        Ok(Pass::Complete)
    }

    /// Tell how the copying stands, when it is not as before. Numbers alone
    /// are told at most once a second, since a pass can send many sessions.
    fn tell(&mut self, phase: Phase) {
        if let Some((last, at)) = &self.told {
            let is_count = matches!(
                (last, &phase),
                (Phase::Copying { .. }, Phase::Copying { .. })
            );
            if *last == phase || (is_count && at.elapsed() < LOOK) {
                return;
            }
        }
        (self.progress)(phase.clone());
        self.told = Some((phase, Instant::now()));
    }

    fn refresh(&mut self) -> Result<(), Error> {
        self.held = self
            .site
            .held()?
            .into_iter()
            .map(|h| ((h.attrs.session_type.clone(), h.id.clone()), h))
            .collect();
        self.settled.clear();
        self.failed.clear();
        self.refresh_at = None;
        Ok(())
    }

    /// The sessions that may have something to send, and how many there are
    /// with those that do not.
    fn changed(&mut self, now: SystemTime) -> (Vec<Found<'a>>, usize) {
        let mut found = Vec::new();
        for source in self.sources {
            let key = (source.collector.session_type(), source.url());
            match source.sessions() {
                Ok(sessions) => {
                    self.logged.remove(&key);
                    found.extend(
                        sessions
                            .into_iter()
                            .map(|session| Found { source, session }),
                    );
                }
                Err(e) => self.log_failure(key, &format!("{}: {e:#}", source.name)),
            }
        }
        let mut found = select(found, now, self.days, None);
        if let Some(since) = self.since {
            found.retain(|found| found.session.modified >= since);
        }
        let total = found.len();
        found.retain(|found| {
            let key = key(found);
            let stamp = (found.session.modified, found.session.size);
            !self.failed.contains(&key) && self.settled.get(&key) != Some(&stamp)
        });
        // One that keeps failing must not hold up the others.
        found.sort_by_key(|found| {
            let has_failed = self.logged.contains_key(&key(found));
            (has_failed, Reverse(found.session.modified))
        });
        (found, total)
    }

    fn push(&mut self, found: &Found) -> Result<(), Error> {
        let Found { source, session } = found;
        let key = key(found);
        let held_key = (key.0.to_string(), key.1.clone());
        let mut held = self.held.remove(&held_key);
        let result = self.site.push(source, session, &mut held);
        if let Some(held) = held {
            self.held.insert(held_key, held);
        }
        let name = format!("{}  {}", source.name, session.id);
        let pushed = match result {
            Ok(pushed) => pushed,
            Err(e @ (Error::NotLoggedIn(_) | Error::Deleted)) => return Err(e),
            Err(Error::Session(e)) => {
                self.log_failure(key.clone(), &format!("{name}  failed: {e:#}"));
                self.failed.insert(key);
                // What the server has may not be what is kept here, as when
                // the user deleted it.
                self.refresh_at
                    .get_or_insert_with(|| Instant::now() + RETRY_AFTER);
                return Ok(());
            }
            Err(Error::Unavailable(e)) => {
                self.logged.insert(key, format!("{e:#}"));
                self.refresh_at = Some(Instant::now());
                return Err(Error::Unavailable(e));
            }
        };
        self.logged.remove(&key);
        let is_waiting = matches!(pushed, Pushed::Waiting(_));
        match pushed {
            Pushed::Sent(sent) | Pushed::Waiting(sent) if sent.bytes > 0 => {
                let line = format!("{name}  sent {sent}");
                self.screen.copied(&source.name, &session.id, &line);
            }
            _ => {}
        }
        if !is_waiting {
            self.settled.insert(key, (session.modified, session.size));
        }
        Ok(())
    }

    /// Log a failure unless it is the one logged last for `key`.
    fn log_failure(&mut self, key: Key, message: &str) {
        if self.logged.get(&key).is_none_or(|last| last != message) {
            self.screen.note(message);
            self.logged.insert(key, message.to_string());
        }
    }
}

fn key(found: &Found) -> Key {
    let session_type = found.source.collector.session_type();
    (session_type, found.session.id.clone())
}

/// How long a pass goes on before the sessions are listed again.
const MAX_PASS: Duration = Duration::from_secs(30);

/// How long a session that failed is left before it is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect;
    use crate::fake_server::{self, FakeServer, SECRET};

    const FIRST: &str = "11111111-a777-460d-8250-d9bf35a538e1";
    const SECOND: &str = "22222222-a777-460d-8250-d9bf35a538e1";

    /// A Claude source with nothing in it.
    fn source(root: &Path) -> Vec<Source> {
        fs::create_dir_all(root.join("projects/p")).unwrap();
        vec![Source {
            name: "claude".to_string(),
            collector: collect::known(&Config::default()).0.remove(0).collector,
            root: root.to_path_buf(),
        }]
    }

    fn file(root: &Path, id: &str) -> PathBuf {
        root.join(format!("projects/p/{id}.jsonl"))
    }

    fn pass(sender: &mut Sender) {
        let pass = sender.pass(SystemTime::now()).unwrap();
        assert_eq!(pass, Pass::Complete);
    }

    #[test]
    fn each_pass_sends_only_what_changed() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let mut sender = Sender::new(
            Site::new(&client, SECRET, "box", None),
            &sources,
            None,
            Screen::new(),
        );
        fs::write(file(home.path(), FIRST), "one\n").unwrap();
        assert_eq!(sender.screen.summary(), [""; 0]);
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\n");
        assert_eq!(sender.screen.summary(), ["Copied 1 Claude Code session"]);

        let before = server.requests();
        pass(&mut sender);
        assert_eq!(server.requests(), before);

        fs::write(file(home.path(), FIRST), "one\ntwo\n").unwrap();
        fs::write(file(home.path(), SECOND), "new\n").unwrap();
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\ntwo\n");
        assert_eq!(server.content("claude", SECOND).unwrap(), b"new\n");
        assert_eq!(sender.screen.summary(), ["Copied 2 Claude Code sessions"]);
        // Two for each session, and the list was not asked for again
        assert_eq!(server.requests(), before + 4);
    }

    #[test]
    fn it_goes_on_after_the_server_was_away() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let mut sender = Sender::new(
            Site::new(&client, SECRET, "box", None),
            &sources,
            None,
            Screen::new(),
        );
        fs::write(file(home.path(), FIRST), "one\n").unwrap();
        pass(&mut sender);

        fs::write(file(home.path(), FIRST), "one\ntwo\n").unwrap();
        server.answer_all_with(Some(502));
        for _ in 0..2 {
            let result = sender.pass(SystemTime::now());
            assert!(matches!(result, Err(Error::Unavailable(_))), "{result:?}");
        }
        server.answer_all_with(None);
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn a_session_that_fails_is_tried_again_and_holds_up_no_other() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let mut sender = Sender::new(
            Site::new(&client, SECRET, "box", None),
            &sources,
            None,
            Screen::new(),
        );
        fs::write(file(home.path(), FIRST), "one\n").unwrap();
        pass(&mut sender);

        // The user deleted the data, so content cannot be added to it.
        server.delete_all();
        fs::write(file(home.path(), SECOND), "new\n").unwrap();
        fs::write(file(home.path(), FIRST), "one\ntwo\n").unwrap();
        pass(&mut sender);
        assert_eq!(server.content("claude", SECOND).unwrap(), b"new\n");
        assert_eq!(server.content("claude", FIRST).unwrap(), b"");
        let before = server.requests();
        pass(&mut sender);
        assert_eq!(server.requests(), before);

        sender.refresh_at = Some(Instant::now());
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn data_that_was_deleted_is_not_sent_again_unasked() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let sender = |deletion| {
            let site = Site::new(&client, SECRET, "box", deletion);
            Sender::new(site, &sources, None, Screen::new())
        };
        fs::write(file(home.path(), FIRST), "one\n").unwrap();
        let mut first = sender(None);
        pass(&mut first);
        let known = first.site.deletion();
        assert_eq!(known, Some(0));

        server.delete_data();
        // One that runs finds it when it sends, and one that starts before.
        fs::write(file(home.path(), FIRST), "one\ntwo\n").unwrap();
        for mut sender in [first, sender(known)] {
            let result = sender.pass(SystemTime::now());
            assert!(matches!(result, Err(Error::Deleted)), "{result:?}");
        }
        assert_eq!(server.content("claude", FIRST), None);

        // As after the user resumed it
        pass(&mut sender(None));
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn sessions_from_before_the_history_are_passed_over_until_they_change() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let path = file(home.path(), FIRST);
        fs::write(&path, "one\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(1000);
        let opened = File::options().write(true).open(&path).unwrap();
        opened.set_modified(old).unwrap();
        fs::write(file(home.path(), SECOND), "new\n").unwrap();
        let site = Site::new(&client, SECRET, "box", None);
        let mut sender = Sender::new(site, &sources, None, Screen::new());
        sender.since = Some(old + Duration::from_secs(500));
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST), None);
        assert!(server.content("claude", SECOND).is_some());
        fs::write(&path, "one\ntwo\n").unwrap();
        pass(&mut sender);
        assert_eq!(server.content("claude", FIRST).unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn a_login_that_is_refused_ends_the_run() {
        let home = tempfile::tempdir().unwrap();
        let (server, sources) = (FakeServer::start(), source(home.path()));
        let client = server.client();
        let mut sender = Sender::new(
            Site::new(&client, "wrong", "box", None),
            &sources,
            None,
            Screen::new(),
        );
        let result = sender.pass(SystemTime::now());
        assert!(matches!(result, Err(Error::NotLoggedIn(_))), "{result:?}");
    }

    #[test]
    fn one_run_goes_on_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connect/run.lock");
        let first = lock(&path).unwrap();
        assert!(first.is_some());
        assert!(lock(&path).unwrap().is_none());
        drop(first);
        assert!(lock(&path).unwrap().is_some());
    }

    #[test]
    fn a_record_that_was_waiting_is_sent_with_no_change_to_the_session() {
        let (server, waiting) = (FakeServer::start(), fake_server::Waiting::new());
        let client = server.client();
        let sources = [Source {
            name: "waiting".to_string(),
            collector: waiting,
            root: PathBuf::from("/x"),
        }];
        let site = || Site::new(&client, SECRET, "box", None);
        let mut sender = Sender::new(site(), &sources, None, Screen::new());
        pass(&mut sender);
        assert_eq!(server.content("waiting", "ses_1").unwrap(), b"1");
        waiting.finish();
        pass(&mut sender);
        assert_eq!(server.content("waiting", "ses_1").unwrap(), b"12");
        let before = server.requests();
        pass(&mut sender);
        assert_eq!(server.requests(), before);

        // As when the program was started again in between
        server.delete_all();
        waiting.start_again();
        pass(&mut Sender::new(site(), &sources, None, Screen::new()));
        waiting.finish();
        pass(&mut Sender::new(site(), &sources, None, Screen::new()));
        assert_eq!(server.content("waiting", "ses_1").unwrap(), b"12");
    }
}

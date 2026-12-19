//! The `status` command: who the user is, what is running, and how the
//! sessions here stand with the server, or with `--stored` what the server
//! has.

use chrono::Local;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Display, Formatter};
use std::thread::{self, ScopedJoinHandle};
use std::time::Duration;

use anyhow::{Context, anyhow};
use gage_connect::connection::{self, Connection};
use indicatif::ProgressBar;

use crate::client::{Client, not_logged_in};
use crate::cmd_auth;
use crate::cmd_background;
use crate::cmd_sessions::{self, human_size, sessions_of};
use crate::collect::{self, Session, Source};
use crate::config::{self, Config};
use crate::error::CliError;
use crate::process::{self, Process, Record};
use crate::push::{self, Standing};
use crate::release;
use crate::screen::area_style;
use crate::wire::Held;

pub fn run(client: &Client) -> Result<(), CliError> {
    let config = Config::load(&config::path())?;
    let site = config.site()?;
    let connection =
        Connection::load(&connection::path()).context("reading the connection record")?;
    let spinner = start_spinner();
    let (latest, user, held) = thread::scope(|scope| {
        let latest = scope.spawn(release::latest);
        let user = scope.spawn(|| cmd_auth::logged_in_as(client));
        let held = cmd_sessions::held(client);
        (joined(latest), joined(user), held)
    });
    let processes = process::others();
    let (sources, unknown) = collect::known(&config);
    let sources: Vec<_> = sources
        .into_iter()
        .map(|source| {
            let sessions = sessions_of(&source);
            (source, sessions)
        })
        .collect();
    spinner.finish_and_clear();
    // What is known locally is shown even when the server is down.
    let user = match user {
        Ok(Some(login)) => login,
        Ok(None) => "Not logged in".to_string(),
        Err(e) => format!("Unknown: {e:#}"),
    };
    row("Version", &release::describe(release::INSTALLED, &latest));
    row("Server", client.server());
    row("User", &user);
    row("Site", &site);
    row("Claude", claude_code(connection.as_ref()));
    row("Run in background", &cmd_background::standing());
    row("Icon", cmd_background::icon());
    row("History", &history(&config));
    println!();
    match processes {
        Ok(processes) if processes.is_empty() => {
            row("Running", "There are no running collectors");
        }
        Ok(processes) => {
            println!("Running");
            let record = Record::load(&process::record_path());
            for line in process_lines(&processes, record.as_ref(), &site) {
                println!("  {line}");
            }
        }
        Err(e) => println!("Running\n  unknown: {e:#}"),
    }
    println!();
    let held: Option<HashMap<_, _>> = match held {
        Ok(held) => {
            println!("Sources");
            let key = |h: &Held| (h.attrs.session_type.clone(), h.id.clone());
            Some(held.into_iter().map(|h| (key(&h), h)).collect())
        }
        Err(e) => {
            println!("Sources (what the server has is unknown: {e:#})");
            None
        }
    };
    let mut rows = vec![["Name", "Sessions", "Size", "Status", "Location"].map(String::from)];
    for (source, sessions) in sources {
        let sessions = sessions?;
        let size = sessions.iter().map(|s| s.size).sum();
        let chosen = config.connect.sources.as_ref();
        let is_chosen = chosen.is_none_or(|names| names.contains(&source.name));
        let sync = held
            .as_ref()
            .map(|held| Sync::of(&source, &sessions, held, &site));
        rows.push([
            source.name,
            sessions.len().to_string(),
            human_size(size),
            sync_text(sync.as_ref(), is_chosen),
            source.root.display().to_string(),
        ]);
    }
    for source in unknown {
        let status = "Not supported".to_string();
        rows.push([source, String::new(), String::new(), status, String::new()]);
    }
    for line in table(&rows) {
        println!("  {line}");
    }
    Ok(())
}

/// The lines of a table of sources, the first of which has the titles. Each
/// column is as wide as its widest cell, and the numbers are to the right.
fn table(rows: &[[String; 5]]) -> Vec<String> {
    let width = |cell: fn(&[String; 5]) -> &String| {
        rows.iter().map(|row| cell(row).len()).max().unwrap_or(0)
    };
    let (name, sessions) = (width(|[n, ..]| n), width(|[_, n, ..]| n));
    let (size, status) = (width(|[_, _, n, ..]| n), width(|[_, _, _, n, _]| n));
    rows.iter()
        .map(|[n, count, bytes, state, location]| {
            let line = format!(
                "{n:name$}  {count:>sessions$}  {bytes:>size$}  {state:status$}  {location}"
            );
            line.trim_end().to_string()
        })
        .collect()
}

/// Show that the status is being looked up. This is drawn on stderr, and
/// only when that is a terminal.
fn start_spinner() -> ProgressBar {
    let spinner = ProgressBar::new_spinner()
        .with_style(area_style("{spinner} {msg}"))
        .with_message("Checking status...");
    spinner.enable_steady_tick(Duration::from_millis(100));
    spinner
}

fn joined<T>(handle: ScopedJoinHandle<T>) -> T {
    handle.join().expect("a request should not panic")
}

/// Print a label and its value, with the values in one column.
fn row(label: &str, value: &str) {
    // As wide as the longest label
    println!("{label:17}  {value}");
}

/// How far back sessions are copied.
fn history(config: &Config) -> String {
    match config.connect.since {
        None => "All sessions".to_string(),
        Some(since) => format!(
            "Since {}",
            since.with_timezone(&Local).format("%Y-%m-%d %H:%M")
        ),
    }
}

/// A line for each process. `record` is what the `run` of this Gage home
/// said of itself, which may be one that has ended.
fn process_lines(processes: &[Process], record: Option<&Record>, site: &str) -> Vec<String> {
    let widest = |text: fn(&Process) -> String| {
        let widths = processes.iter().map(|p| text(p).len());
        widths.max().unwrap_or(0)
    };
    let command_width = widest(|p| p.command.clone());
    let pid_width = widest(|p| p.pid.to_string());
    let time_width = widest(|p| human_time(p.running_for));
    processes
        .iter()
        .map(|process| {
            let record = record.filter(|r| r.pid == process.pid);
            let server = match record {
                Some(record) => Some(&record.server),
                None => process.server.as_ref(),
            };
            let mut line = format!(
                "{:command_width$}  pid {:>pid_width$}  {:>time_width$}  {}",
                process.command,
                process.pid,
                human_time(process.running_for),
                server.map_or("server not known", |server| server),
            );
            if let Some(record) = record {
                line += &format!("  {}", record.sources.join(", "));
                if let Some(days) = record.days {
                    line += &format!("  last {days} days");
                }
                if record.site != site {
                    line += &format!("  site {}", record.site);
                }
                if record.version != release::INSTALLED {
                    line += &format!("  version {}", record.version);
                }
            }
            line
        })
        .collect()
}

/// A length of time in its two largest units.
fn human_time(time: Duration) -> String {
    let seconds = time.as_secs();
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86400);
    if days > 0 {
        format!("{days}d {}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {}m", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}m {}s", seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

/// How the sessions of a source stand with the server.
#[derive(Debug, Default, PartialEq)]
struct Sync {
    current: usize,
    behind: usize,
    not_sent: usize,
    /// How much there is to send, in bytes, of the sessions for which that
    /// is known.
    to_send: u64,
    /// Those the server has from this source that are no longer here.
    only_on_server: usize,
}

impl Sync {
    /// Compare `sessions`, which are all that `source` has, with what the
    /// server has by session type and id.
    fn of(
        source: &Source,
        sessions: &[Session],
        held: &HashMap<(String, String), Held>,
        site: &str,
    ) -> Self {
        let session_type = source.collector.session_type();
        let mut sync = Self::default();
        for session in sessions {
            let held = held.get(&(session_type.to_string(), session.id.clone()));
            let size = match push::standing(source, session, held, site) {
                Standing::Current => {
                    sync.current += 1;
                    None
                }
                Standing::Behind(size) => {
                    sync.behind += 1;
                    size
                }
                Standing::NotSent(size) => {
                    sync.not_sent += 1;
                    size
                }
            };
            sync.to_send += size.unwrap_or(0);
        }
        let here: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        let url = source.url();
        sync.only_on_server = held
            .values()
            .filter(|h| h.attrs.site == site && h.attrs.source == url)
            .filter(|h| !here.contains(h.id.as_str()))
            .count();
        sync
    }

    /// Whether the server has anything of the source.
    fn is_copied(&self) -> bool {
        self.current + self.behind + self.only_on_server > 0
    }
}

impl Display for Sync {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let mut parts = Vec::new();
        for (count, what) in [
            (self.behind, "behind"),
            (self.not_sent, "not sent"),
            (self.only_on_server, "only on server"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {what}"));
            }
        }
        if parts.is_empty() {
            parts.push(if self.current > 0 {
                "Up to date".to_string()
            } else {
                "No sessions".to_string()
            });
        }
        f.write_str(&parts.join(", "))?;
        if self.to_send > 0 {
            write!(f, " ({} to send)", human_size(self.to_send))?;
        }
        Ok(())
    }
}

/// What to say of how a source stands with the server. `sync` is `None`
/// when that is not known. A source that is not chosen can still have been
/// copied, as by a `run` that names it.
fn sync_text(sync: Option<&Sync>, is_chosen: bool) -> String {
    match (sync, is_chosen) {
        (None, true) => "Unknown".to_string(),
        (Some(sync), true) => sync.to_string(),
        (Some(sync), false) if sync.is_copied() => format!("{sync} (not chosen)"),
        (_, false) => "Not chosen".to_string(),
    }
}

/// Whether this program added Gage to Claude Code.
fn claude_code(connection: Option<&Connection>) -> &'static str {
    if connection.is_some_and(|c| c.claude_code) {
        "Added"
    } else {
        "Not added (run gage-connect mcp add)"
    }
}

pub fn run_stored(client: &Client) -> Result<(), CliError> {
    let server = client.server();
    let spinner = start_spinner();
    let login = cmd_auth::logged_in_as(client);
    let held = match &login {
        Ok(Some(_)) => cmd_sessions::held(client),
        _ => Ok(Vec::new()),
    };
    // Cleared before an error is shown too
    spinner.finish_and_clear();
    let Some(login) = login? else {
        return Err(anyhow!(not_logged_in(server)).into());
    };
    let held = held?;
    println!("Server  {server}");
    println!("User    {login}");
    if held.is_empty() {
        println!();
        println!("No sessions");
    }
    for (site, types) in totals(&held) {
        println!();
        println!("{site}");
        let width = types.keys().map(|t| t.len()).max().unwrap_or(0);
        for (session_type, total) in types {
            let partial = match total.partial {
                0 => String::new(),
                n => format!("  ({n} not complete)"),
            };
            println!(
                "  {session_type:width$}  {:>6} sessions  {:>8}{partial}",
                total.sessions,
                human_size(total.size),
            );
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
struct Total {
    sessions: usize,
    /// The content the server has, in bytes.
    size: u64,
    /// Sessions whose content has not all arrived.
    partial: usize,
}

/// What the server has, by site and then by session type.
fn totals(held: &[Held]) -> BTreeMap<&str, BTreeMap<&str, Total>> {
    let mut sites: BTreeMap<&str, BTreeMap<&str, Total>> = BTreeMap::new();
    for session in held {
        let types = sites.entry(&session.attrs.site).or_default();
        let total = types.entry(&session.attrs.session_type).or_default();
        total.sessions += 1;
        total.size += session.size;
        total.partial += usize::from(!session.is_whole());
    }
    sites
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fake_server::{FakeServer, SECRET};
    use crate::push::Site;
    use crate::wire::Attrs;

    #[test]
    fn totals_are_kept_by_site_and_type() {
        let held = |site: &str, session_type: &str, size| Held {
            id: "x".to_string(),
            size,
            attrs: Attrs {
                session_type: session_type.to_string(),
                content_format: "claude-jsonl 1".to_string(),
                site: site.to_string(),
                source: "claude:/x".to_string(),
                native_id: "x".to_string(),
                project: "p".to_string(),
                native_mtime: 1,
                native_size: 10,
                cursor: None,
            },
        };
        let held = [
            held("zuni", "pi", 10),
            held("zuni", "claude", 10),
            held("chi01", "claude", 10),
            held("zuni", "claude", 4),
        ];
        let total = |sessions, size, partial| Total {
            sessions,
            size,
            partial,
        };
        assert_eq!(
            totals(&held),
            BTreeMap::from([
                ("chi01", BTreeMap::from([("claude", total(1, 10, 0))])),
                (
                    "zuni",
                    BTreeMap::from([("claude", total(2, 14, 1)), ("pi", total(1, 10, 0))])
                ),
            ])
        );
    }

    #[test]
    fn a_source_is_compared_with_what_the_server_has() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("projects/p");
        fs::create_dir_all(&dir).unwrap();
        let ids = ["1", "2", "3", "4"].map(|n| format!("{n}1111111-a777-460d-8250-d9bf35a538e1"));
        for id in &ids {
            fs::write(dir.join(format!("{id}.jsonl")), "0123456789").unwrap();
        }
        let source = Source {
            name: "claude".to_string(),
            collector: collect::known(&Config::default()).0.remove(0).collector,
            root: home.path().to_path_buf(),
        };
        let server = FakeServer::start();
        let client = server.client();
        let site = Site::new(&client, SECRET, "box", None);
        let mut sessions = source.sessions().unwrap();
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        // The server gets the first three. The second then grows, and the
        // third is deleted.
        for session in sessions.iter().take(3) {
            site.push(&source, session, &mut None).unwrap();
        }
        fs::write(dir.join(format!("{}.jsonl", ids[1])), "0123456789more").unwrap();
        fs::remove_file(dir.join(format!("{}.jsonl", ids[2]))).unwrap();
        let held = site.held().unwrap().into_iter();
        let held = held
            .map(|h| ((h.attrs.session_type.clone(), h.id.clone()), h))
            .collect();
        let sessions = source.sessions().unwrap();
        let sync = Sync::of(&source, &sessions, &held, "box");
        assert_eq!(
            sync.to_string(),
            "1 behind, 1 not sent, 1 only on server (14 B to send)"
        );
    }

    #[test]
    fn a_source_is_described_by_its_sync_and_whether_it_is_chosen() {
        let current = Sync {
            current: 2,
            ..Sync::default()
        };
        let not_sent = Sync {
            not_sent: 2,
            ..Sync::default()
        };
        assert_eq!(sync_text(Some(&current), true), "Up to date");
        assert_eq!(sync_text(Some(&not_sent), true), "2 not sent");
        assert_eq!(sync_text(Some(&Sync::default()), true), "No sessions");
        assert_eq!(sync_text(None, true), "Unknown");
        assert_eq!(sync_text(Some(&current), false), "Up to date (not chosen)");
        assert_eq!(sync_text(Some(&not_sent), false), "Not chosen");
        assert_eq!(sync_text(None, false), "Not chosen");
    }

    #[test]
    fn a_table_has_a_column_for_each_value() {
        let row = |cells: [&str; 5]| cells.map(String::from);
        let rows = [
            row(["Name", "Sessions", "Size", "Status", "Location"]),
            row(["claude", "2317", "1.9 GB", "1 behind (2 kB to send)", "/a"]),
            row(["pi", "7", "439.5 kB", "Up to date", "/b/c"]),
            row(["other", "", "", "Not supported", ""]),
        ];
        assert_eq!(
            table(&rows),
            [
                "Name    Sessions      Size  Status                   Location",
                "claude      2317    1.9 GB  1 behind (2 kB to send)  /a",
                "pi             7  439.5 kB  Up to date               /b/c",
                "other                       Not supported",
            ]
        );
    }

    #[test]
    fn a_process_is_described_by_the_record_that_has_its_pid() {
        let process = |pid, command: &str, seconds| Process {
            pid,
            running_for: Duration::from_secs(seconds),
            command: command.to_string(),
            server: None,
        };
        let processes = [process(5, "run", 30371), process(1234, "push", 12)];
        let mut record = Record {
            pid: 5,
            version: release::INSTALLED.to_string(),
            server: "http://x".to_string(),
            site: "box".to_string(),
            sources: vec!["claude".to_string(), "pi".to_string()],
            days: None,
        };
        let lines = |record: &Record| process_lines(&processes, Some(record), "box");
        assert_eq!(
            lines(&record),
            [
                "run   pid    5  8h 26m  http://x  claude, pi",
                "push  pid 1234     12s  server not known",
            ]
        );
        record.days = Some(7);
        record.site = "old".to_string();
        record.version = "0.0.1".to_string();
        assert_eq!(
            lines(&record)[0],
            "run   pid    5  8h 26m  http://x  claude, pi  last 7 days  site old  version 0.0.1"
        );
        record.pid = 6;
        assert!(lines(&record)[0].ends_with("server not known"));
        assert!(process_lines(&[], None, "box").is_empty());
    }
}

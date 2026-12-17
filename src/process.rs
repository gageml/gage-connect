//! The `gage-connect` processes of the user on this computer, and what a
//! `run` records of itself for them to be described by.

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
#[cfg(unix)]
use std::process::Command;
use std::time::Duration;

use anyhow::Context;
#[cfg(unix)]
use anyhow::bail;
use gage_connect::connection;
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// What a `run` is doing. The process listing does not say it, since most
/// of it comes from the config and the login.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub pid: u32,
    pub version: String,
    pub server: String,
    pub site: String,
    /// The names of the sources it sends from.
    pub sources: Vec<String>,
    /// Only sessions modified in this many days are sent.
    pub days: Option<u32>,
}

impl Record {
    /// The record at `path`. One that cannot be read is as good as none,
    /// since all it does is describe a process that is found without it.
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }
}

/// Where the one `run` of this Gage home records itself. The record stays
/// when the process ends, and is about a process only when that has its
/// pid.
pub fn record_path() -> PathBuf {
    connection::path().with_file_name("run.json")
}

#[derive(Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub running_for: Duration,
    /// The subcommand, such as `run`.
    pub command: String,
    /// The server, when the command line names it.
    pub server: Option<String>,
}

/// The user's `gage-connect` processes other than this one.
#[cfg(windows)]
pub fn others() -> anyhow::Result<Vec<Process>> {
    let mut system = System::new().context("listing the processes")?;
    let wanted = ProcessRefreshKind::nothing()
        .with_cmd(UpdateKind::Always)
        .with_user(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, wanted);
    let this = system
        .process(Pid::from_u32(process::id()))
        .context("this process is not listed")?;
    Ok(system
        .processes()
        .values()
        .filter(|p| p.pid() != this.pid() && p.user_id() == this.user_id())
        .filter_map(|p| {
            let words: Vec<_> = p.cmd().iter().map(|word| word.to_string_lossy()).collect();
            let words = words.iter().map(AsRef::as_ref);
            described(p.pid().as_u32(), Duration::from_secs(p.run_time()), words)
        })
        .collect())
}

/// The user's `gage-connect` processes other than this one.
#[cfg(unix)]
pub fn others() -> anyhow::Result<Vec<Process>> {
    // SAFETY: getuid has no preconditions and cannot fail
    let uid = unsafe { libc::getuid() };
    // These options mean the same on Linux and macOS. Two of `-w` keep
    // long command lines whole.
    let output = Command::new("ps")
        .args(["-ww", "-U", &uid.to_string()])
        .args(["-o", "pid=", "-o", "etime=", "-o", "args="])
        .output()
        .context("running ps")?;
    if !output.status.success() {
        bail!("ps ended with {}", output.status);
    }
    let mut processes: Vec<_> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse)
        .collect();
    processes.retain(|p| p.pid != process::id());
    Ok(processes)
}

/// The process on a line of `ps`, when it is a `gage-connect` command.
#[cfg(unix)]
fn parse(line: &str) -> Option<Process> {
    let mut words = line.split_whitespace();
    let pid = words.next()?.parse().ok()?;
    let running_for = elapsed(words.next()?)?;
    described(pid, running_for, words)
}

/// The process with the command line `words`, when that is of a
/// `gage-connect` command.
fn described<'a>(
    pid: u32,
    running_for: Duration,
    mut words: impl Iterator<Item = &'a str>,
) -> Option<Process> {
    let program = Path::new(words.next()?);
    let program = if cfg!(windows) {
        program.file_stem()?
    } else {
        program.file_name()?
    };
    if program != env!("CARGO_PKG_NAME") {
        return None;
    }
    let (mut command, mut server) = (None, None);
    while let Some(word) = words.next() {
        if word == "--server" {
            server = words.next();
        } else if let Some(url) = word.strip_prefix("--server=") {
            server = Some(url);
        } else if command.is_none() && !word.starts_with('-') {
            command = Some(word.to_string());
        }
    }
    Some(Process {
        pid,
        running_for,
        command: command?,
        server: server.map(|url| url.trim_end_matches('/').to_string()),
    })
}

/// The time that `ps` writes as `[[days-]hours:]minutes:seconds`.
#[cfg(unix)]
fn elapsed(text: &str) -> Option<Duration> {
    let (days, time) = text.split_once('-').unwrap_or(("0", text));
    let mut seconds = 0;
    for part in time.split(':') {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    Some(Duration::from_secs(
        days.parse::<u64>().ok()? * 24 * 60 * 60 + seconds,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_process_is_known_by_its_program_and_command() {
        let process = |pid, seconds, command: &str, server: Option<&str>| {
            Some(Process {
                pid,
                running_for: Duration::from_secs(seconds),
                command: command.to_string(),
                server: server.map(str::to_string),
            })
        };
        assert_eq!(
            parse(" 7791    08:26:11 /home/ada/bin/gage-connect run claude --days 7"),
            process(7791, 30371, "run", None)
        );
        assert_eq!(
            parse("12 1-00:00:02 gage-connect --server http://x:3000/ push"),
            process(12, 86402, "push", Some("http://x:3000"))
        );
        assert_eq!(
            parse("12 00:02 gage-connect push --server=http://x"),
            process(12, 2, "push", Some("http://x"))
        );
        assert_eq!(parse("12 00:02 vim /src/gage-connect run"), None);
        assert_eq!(parse("12 00:02 just run run"), None);
        assert_eq!(parse("12 00:02 gage-connect --version"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn processes_can_be_listed() {
        // This test is not a gage-connect command, so it finds itself in no
        // case.
        let others = others().unwrap();
        assert!(others.iter().all(|p| p.pid != process::id()));
    }

    #[test]
    fn a_record_loads_back_and_a_bad_one_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.json");
        assert_eq!(Record::load(&path), None);
        let record = Record {
            pid: 1,
            version: "0.2.0".to_string(),
            server: "http://x".to_string(),
            site: "box".to_string(),
            sources: vec!["claude".to_string()],
            days: Some(7),
        };
        record.save(&path).unwrap();
        assert_eq!(Record::load(&path), Some(record));
        fs::write(&path, "{").unwrap();
        assert_eq!(Record::load(&path), None);
    }
}

//! The collector of Codex sessions, each a file at
//! `sessions/<year>/<month>/<day>/rollout-<time>-<uuid>.jsonl`.
//!
//! The first record of a file says what started the session and in which
//! directory. Files that Codex compressed or archived are not read.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::Deserialize;

use crate::wire::is_uuid;

use super::{Collector, Content, Session, entries, root_of};

/// How many directories are between `sessions` and a file.
const DEPTH: usize = 3;

/// The length of a time such as `2026-12-16T15-23-22`.
const TIME_LEN: usize = 19;

#[derive(Debug)]
pub struct Codex;

impl Collector for Codex {
    fn session_type(&self) -> &'static str {
        "codex"
    }

    fn content_format(&self) -> &'static str {
        "codex-rollout 1"
    }

    fn default_root(&self) -> Option<PathBuf> {
        root_of("CODEX_HOME", ".codex")
    }

    fn sessions(&self, root: &Path) -> anyhow::Result<Vec<Session>> {
        let mut sessions = Vec::new();
        collect(&root.join("sessions"), DEPTH, &mut sessions)?;
        Ok(sessions)
    }

    fn content(&self, session: &Session) -> Content {
        Content::File(session.path.clone())
    }
}

/// Add the sessions in the directories `depth` levels below `dir`.
fn collect(dir: &Path, depth: usize, sessions: &mut Vec<Session>) -> io::Result<()> {
    for entry in entries(dir)? {
        let path = entry.path();
        if depth > 0 {
            if path.is_dir() {
                collect(&path, depth - 1, sessions)?;
            }
            continue;
        }
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(session_id) else {
            continue;
        };
        match session(id, path) {
            Ok(session) => sessions.extend(session),
            // Removed since the directory was read
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The session in the file at `path`, or `None` when it is not one that a
/// person started or its first record is not written yet.
fn session(id: &str, path: PathBuf) -> io::Result<Option<Session>> {
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() {
        return Ok(None);
    }
    let Some(start) = start_of(&path)? else {
        return Ok(None);
    };
    if !start.is_by_user {
        return Ok(None);
    }
    Ok(Some(Session {
        id: id.to_string(),
        native_id: id.to_string(),
        project: start.project,
        path,
        size: metadata.len(),
        modified: metadata.modified()?,
    }))
}

/// The id in the name of a session file.
fn session_id(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let id = rest.get(TIME_LEN..)?.strip_prefix('-')?;
    is_uuid(id).then_some(id)
}

/// What the first record of a file says of the session.
#[derive(Debug, Clone, Default)]
struct Start {
    project: String,
    is_by_user: bool,
}

#[derive(Deserialize)]
struct FirstRecord {
    #[serde(default)]
    payload: Meta,
}

#[derive(Default, Deserialize)]
struct Meta {
    cwd: Option<String>,
    /// `user`, or the name of what else started the session, such as a
    /// sub-agent. Earlier versions of Codex do not write it.
    thread_source: Option<String>,
}

/// What was read of each file. The first record does not change, and the
/// sources are looked through every few seconds.
static STARTS: LazyLock<Mutex<HashMap<PathBuf, Start>>> = LazyLock::new(Mutex::default);

/// Read the first record of the file at `path`, or `None` when it is not
/// written to its end. As in Gage, a record that cannot be read is taken to
/// be of a session that a person started.
fn start_of(path: &Path) -> io::Result<Option<Start>> {
    if let Some(start) = STARTS.lock().expect("no holder panics").get(path) {
        return Ok(Some(start.clone()));
    }
    let mut line = Vec::new();
    BufReader::new(File::open(path)?).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Ok(None);
    }
    let meta = serde_json::from_slice::<FirstRecord>(&line)
        .map(|record| record.payload)
        .unwrap_or_default();
    let start = Start {
        project: meta.cwd.as_deref().map(project_name).unwrap_or_default(),
        is_by_user: meta.thread_source.is_none_or(|source| source == "user"),
    };
    STARTS
        .lock()
        .expect("no holder panics")
        .insert(path.to_path_buf(), start.clone());
    Ok(Some(start))
}

/// The name of the project in the directory `cwd`, as Claude Code makes it,
/// so that a directory is the same project for both.
fn project_name(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

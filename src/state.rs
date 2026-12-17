//! What the programs of Gage on this computer tell each other through files
//! in the Gage home: what the user wants of the copying, and how it stands.

use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
#[cfg(unix)]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::connection;

/// What the user wants of the copying. The program that copies looks at it
/// every few seconds.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Control {
    /// Nothing is copied until the user resumes it.
    pub is_paused: bool,
    /// It is paused because the user's data was deleted from the server.
    pub is_deleted: bool,
    /// The deletion of the user's data that this computer knows of, as the
    /// server numbers them. `None` is to take the server's latest as known.
    pub deletion: Option<i64>,
}

impl Control {
    pub fn load() -> io::Result<Self> {
        Ok(load(&control_path())?.unwrap_or_default())
    }

    pub fn save(&self) -> io::Result<()> {
        save(&control_path(), self)
    }

    /// Go on copying. After a deletion this sends what is chosen again. A
    /// deletion that this computer does not know of yet still stops it.
    pub fn resume(&mut self) {
        if self.is_deleted {
            *self = Self::default();
        }
        self.is_paused = false;
    }

    /// Nothing is copied, since the user's data was deleted.
    pub fn deleted() -> Self {
        Self {
            is_paused: true,
            is_deleted: true,
            deletion: None,
        }
    }
}

/// How the copying stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "snake_case")]
pub enum Phase {
    Starting,
    /// The server has `done` of `total` sessions, and the rest is sent.
    Copying {
        done: usize,
        total: usize,
    },
    /// The server has all sessions but those that `failed`.
    UpToDate {
        total: usize,
        failed: usize,
    },
    Paused,
    /// Paused because the user's data was deleted from the server.
    Deleted,
    /// The server cannot be reached. It is tried again.
    Offline,
    /// The user has to sign in again.
    SignedOut,
    Stopped,
    /// It cannot go on until the user corrects what `reason` says.
    Failed {
        reason: String,
    },
}

/// What the program that copies says of itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub phase: Phase,
    pub version: String,
    pub server: String,
    pub site: String,
    pub agents: Vec<AgentSessions>,
    /// Sessions from before this time are not copied, in UNIX seconds.
    pub since: Option<i64>,
}

/// A source that has sessions on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessions {
    /// The name of the source, as the commands take it.
    pub name: String,
    /// What the user calls it.
    pub label: String,
    pub sessions: usize,
    /// Whether the user chose to have them copied.
    pub is_chosen: bool,
}

impl Activity {
    pub fn load() -> io::Result<Option<Self>> {
        load(&activity_path())
    }

    pub fn save(&self) -> io::Result<()> {
        save(&activity_path(), self)
    }
}

fn load<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Replace the file at `path` in one step, so that another program never
/// reads a part of it.
fn save(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("{}.part", std::process::id()));
    fs::write(&part, serde_json::to_string_pretty(value)?)?;
    // Windows refuses this while another program, such as a virus scanner,
    // has the file open.
    for _ in 0..20 {
        match fs::rename(&part, path) {
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::rename(part, path)
}

/// Take the lock that the one applet of this user has, with its pid in it.
/// `None` when another applet has it.
pub fn lock_applet() -> io::Result<Option<File>> {
    let path = applet_lock_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    #[cfg_attr(windows, expect(unused_mut))]
    let mut file = open_lock(&path, true)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let pid = std::process::id().to_string();
    // Windows lets no other program read a file that is locked.
    #[cfg(windows)]
    fs::write(applet_pid_path(), pid)?;
    #[cfg(unix)]
    {
        file.set_len(0)?;
        file.write_all(pid.as_bytes())?;
    }
    Ok(Some(file))
}

/// The pid of the applet, when one runs.
pub fn applet_pid() -> io::Result<Option<i32>> {
    #[cfg_attr(windows, expect(unused_mut))]
    let mut file = match open_lock(&applet_lock_path(), false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    match file.try_lock() {
        Ok(()) => Ok(None),
        Err(TryLockError::WouldBlock) => {
            #[cfg(windows)]
            let text = fs::read_to_string(applet_pid_path())?;
            #[cfg(unix)]
            let text = {
                let mut text = String::new();
                file.read_to_string(&mut text)?;
                text
            };
            Ok(text.trim().parse().ok())
        }
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn open_lock(path: &Path, create: bool) -> io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create(create).open(path)
}

fn applet_lock_path() -> PathBuf {
    connection::path().with_file_name("applet.lock")
}

#[cfg(windows)]
fn applet_pid_path() -> PathBuf {
    connection::path().with_file_name("applet.pid")
}

fn control_path() -> PathBuf {
    connection::path().with_file_name("control.json")
}

fn activity_path() -> PathBuf {
    connection::path().with_file_name("activity.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_loads_back_and_leaves_no_other_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connect/activity.json");
        assert_eq!(load::<Activity>(&path).unwrap(), None);
        let activity = Activity {
            phase: Phase::Copying { done: 1, total: 2 },
            version: "1.0.0".to_string(),
            server: "http://x".to_string(),
            site: "box".to_string(),
            agents: vec![AgentSessions {
                name: "claude".to_string(),
                label: "Claude Code".to_string(),
                sessions: 2,
                is_chosen: true,
            }],
            since: Some(1),
        };
        save(&path, &activity).unwrap();
        assert_eq!(load(&path).unwrap(), Some(activity));
        let files = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1);
    }

    #[test]
    fn control_from_an_earlier_version_loads() {
        let control: Control = serde_json::from_str("{}").unwrap();
        assert_eq!(control, Control::default());
    }

    #[test]
    fn resuming_forgets_only_a_deletion_the_user_was_told_of() {
        let mut control = Control {
            is_paused: true,
            is_deleted: false,
            deletion: Some(7),
        };
        control.resume();
        assert_eq!(control.deletion, Some(7));
        assert!(!control.is_paused);
        let mut control = Control::deleted();
        control.resume();
        assert_eq!(control, Control::default());
    }
}

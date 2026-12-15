//! The record of this computer's connection to Gage.

use std::env;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Who this computer is connected to Gage as.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    /// The GitHub login name GitHub gave for the user.
    pub login: String,
    /// The base URL of the Gage server this computer is connected to.
    /// A record written before the server was recorded has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Whether the server was added to Claude Code.
    #[serde(default)]
    pub claude_code: bool,
}

impl Connection {
    /// The connection recorded at `path`, or `None` when this computer
    /// is not connected.
    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, serde_json::to_string_pretty(self)?)
    }

    /// Remove the connection recorded at `path`. Returns whether a
    /// record was there.
    pub fn remove(path: &Path) -> io::Result<bool> {
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

/// Where the connection is recorded: `<gage_home>/connect/connection.json`.
pub fn path() -> PathBuf {
    gage_home().join("connect").join("connection.json")
}

/// The Gage home directory: `GAGE_HOME` when set, otherwise
/// `.gage` in the user's home directory.
pub fn gage_home() -> PathBuf {
    if let Some(home) = env::var_os("GAGE_HOME") {
        PathBuf::from(home)
    } else {
        let home = env::home_dir().expect("the user should have a home directory");
        home.join(".gage")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_connection_loads_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connect").join("connection.json");
        let connection = Connection {
            login: "octocat".to_string(),
            server: Some("http://localhost:3000".to_string()),
            claude_code: true,
        };
        connection.save(&path).unwrap();
        assert_eq!(Connection::load(&path).unwrap(), Some(connection));
    }

    #[test]
    fn a_removed_connection_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connection.json");
        let connection = Connection {
            login: "octocat".to_string(),
            server: None,
            claude_code: false,
        };
        connection.save(&path).unwrap();
        assert!(Connection::remove(&path).unwrap());
        assert_eq!(Connection::load(&path).unwrap(), None);
        assert!(!Connection::remove(&path).unwrap());
    }

    #[test]
    fn a_record_with_only_a_login_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connection.json");
        fs::write(&path, r#"{"login":"octocat"}"#).unwrap();
        let connection = Connection::load(&path).unwrap().unwrap();
        assert_eq!(connection.server, None);
        assert!(!connection.claude_code);
    }

    #[test]
    fn no_record_means_not_connected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connection.json");
        assert_eq!(Connection::load(&path).unwrap(), None);
    }
}

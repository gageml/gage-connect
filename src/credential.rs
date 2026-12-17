//! The secret a Gage server issued to this computer.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use gage_connect::connection;
use serde::{Deserialize, Serialize};

use crate::server;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    /// The base URL of the server that issued the secret. The secret is
    /// sent to no other server.
    pub server: String,
    pub secret: String,
}

impl Credential {
    /// The credential kept at `path`, or `None` when there is none.
    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        match fs::read_to_string(path) {
            Ok(text) => {
                let mut credential: Self = serde_json::from_str(&text)?;
                credential.server = server::current(&credential.server).to_string();
                Ok(Some(credential))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Keep the credential at `path`, readable by this user alone.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        Self::remove(path)?;
        write_private(path, &serde_json::to_string_pretty(self)?)?;
        write_private(
            &authorization_path(path),
            &format!("Bearer {}", self.secret),
        )
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        for path in [path, &authorization_path(path)] {
            match fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Create the file at `path`, readable by this user alone. The mode applies
/// only to a file that this creates, so there must be none.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Where the value of the Authorization header is kept for the credential
/// at `path`. It is for an agent that reads a header from a file and cannot
/// run a command for it.
pub fn authorization_path(path: &Path) -> PathBuf {
    path.with_file_name("authorization")
}

/// Where the credential is kept: beside the connection record.
pub fn path() -> PathBuf {
    connection::path().with_file_name("credential.json")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_saved_credential_loads_back_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connect").join("credential.json");
        let credential = Credential {
            server: "http://127.0.0.1:3000".to_string(),
            secret: "s3cret".to_string(),
        };
        credential.save(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let header = authorization_path(&path);
        assert_eq!(fs::read_to_string(&header).unwrap(), "Bearer s3cret");
        let mode = fs::metadata(&header).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(Credential::load(&path).unwrap(), Some(credential));
        let earlier = r#"{"server":"https://app.gage.io","secret":"s"}"#;
        fs::write(&path, earlier).unwrap();
        let loaded = Credential::load(&path).unwrap().unwrap();
        assert_eq!(loaded.server, "https://gage.io");
        Credential::remove(&path).unwrap();
        assert_eq!(Credential::load(&path).unwrap(), None);
        assert!(!header.exists());
    }
}

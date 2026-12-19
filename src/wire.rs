//! What this program and the server say to each other, and the names the
//! server accepts. The server has its own copy of these.

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How much content to aim to send in one request. The server takes more,
/// since what has a cursor is sent whole and one message can be long.
pub const MAX_CHUNK: usize = 4 * 1024 * 1024;

/// What the server is told of a session. These are facts about the session
/// where it was found, and nothing here is derived from its content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attrs {
    /// The harness, such as `claude`.
    pub session_type: String,
    /// The layout of the content and its version, such as
    /// `claude-jsonl 1`.
    pub content_format: String,
    /// The name of the site the session is at.
    pub site: String,
    /// Where the session was found, such as `claude:/home/ada/.claude`.
    pub source: String,
    /// What the agent calls the session. The session id is this, unless it
    /// is a name that another session can have too.
    pub native_id: String,
    pub project: String,
    /// UNIX time in milliseconds.
    pub native_mtime: i64,
    pub native_size: u64,
    /// Where the next content starts, in terms of the collector that sent
    /// the last. A session that is a file needs none, since the size says
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// A session the server holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    /// How much of the content the server has, in bytes.
    pub size: u64,
    #[serde(flatten)]
    pub attrs: Attrs,
}

impl Held {
    /// Whether all of the content has arrived.
    pub fn is_whole(&self) -> bool {
        self.size >= self.attrs.native_size
    }
}

/// How much of a session's content the server has.
#[derive(Serialize, Deserialize)]
pub struct Size {
    pub size: u64,
}

/// A request to log in, with what proves who the user is.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Login {
    GitHub {
        /// A token GitHub issued to Gage Connect for the user.
        github_token: String,
        /// What this computer is called, which the server shows the user
        /// beside the login. A server that does not know of it ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// The code of an approval in a browser, and the verifier of the program
    /// that asked for it.
    Browser { code: String, verifier: String },
}

/// The answer to an accepted login.
#[derive(Serialize, Deserialize)]
pub struct LoggedIn {
    /// The user's GitHub login.
    pub login: String,
    /// What is sent from here on as `Authorization: Bearer`.
    pub secret: String,
}

/// Who a secret proves the sender to be.
#[derive(Serialize, Deserialize)]
pub struct Status {
    /// The user's GitHub login.
    pub login: String,
}

/// What a deletion of a user's data removed.
#[derive(Serialize, Deserialize)]
pub struct Deleted {
    pub sessions: usize,
}

/// A request to run a query.
#[derive(Serialize, Deserialize)]
pub struct Query {
    pub sql: String,
    pub format: Format,
}

/// The result of a query.
#[derive(Serialize, Deserialize)]
pub struct Answer {
    /// The rows in the format asked for.
    pub text: String,
    pub rows: usize,
    /// What the reader must know of the result, such as that some sessions
    /// are not searched yet.
    #[serde(default)]
    pub note: Option<String>,
}

/// How the rows of a result are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Table,
    Csv,
    Json,
    NdJson,
    Yaml,
}

impl FromStr for Format {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "table" => Ok(Self::Table),
            "csv" => Ok(Self::Csv),
            "json" => Ok(Self::Json),
            "ndjson" => Ok(Self::NdJson),
            "yaml" => Ok(Self::Yaml),
            _ => Err("the formats are table, csv, json, ndjson, and yaml".to_string()),
        }
    }
}

/// Refuse a site name that is empty or more than one line. The error is
/// the reason.
pub fn check_site(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("the site name is empty".to_string());
    }
    if name.contains(['\n', '\r']) {
        return Err(format!("the site name {name:?} has a line break"));
    }
    Ok(())
}

/// `text` with a `-` for each character that a session id cannot have.
pub fn clean(text: &str) -> String {
    text.replace(
        |c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)),
        "-",
    )
}

/// Whether `text` is a UUID in its hyphenated form.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36 && Uuid::try_parse(text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_made_of_what_the_server_accepts() {
        assert_eq!(clean("a/b c_1.2-é"), "a-b-c_1.2--");
        assert!(is_uuid("cf791f70-a777-460d-8250-d9bf35a538e1"));
        assert!(!is_uuid("cf791f70a777460d8250d9bf35a538e1"));
        assert!(!is_uuid("agent-1"));
    }
}

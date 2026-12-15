//! The collector of OpenCode sessions, which are rows of one SQLite
//! database, `opencode.db`.
//!
//! A session is sent as lines of JSON, each a row as it stands: one for the
//! session, then one for each message and, after it, one for each of its
//! parts. `data` is the JSON that OpenCode stored, unchanged.
//!
//! OpenCode changes the rows of a message while the model responds and not
//! once the response is complete, so a message is sent when it is finished.
//! The ids of messages are in the order of their time. When a user undoes
//! messages, OpenCode deletes them, and the server keeps what it was sent.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::wire::clean;
use anyhow::Context;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use super::{Batch, Collector, Content, Record, Records, Session, in_home, set};

/// The last message of a session may never be finished, as when OpenCode
/// was stopped. It is sent as it is once it has not changed for this long.
const GIVEN_UP: Duration = Duration::from_secs(60 * 60);

#[derive(Debug)]
pub struct OpenCode;

impl Collector for OpenCode {
    fn session_type(&self) -> &'static str {
        "opencode"
    }

    fn content_format(&self) -> &'static str {
        "opencode-jsonl 1"
    }

    fn default_root(&self) -> Option<PathBuf> {
        match set("XDG_DATA_HOME") {
            Some(data) => Some(PathBuf::from(data).join("opencode")),
            None => in_home(".local/share/opencode"),
        }
    }

    fn sessions(&self, root: &Path) -> anyhow::Result<Vec<Session>> {
        let path = root.join("opencode.db");
        if !path.exists() {
            return Ok(Vec::new());
        }
        // A session with a parent is of a subagent. `octet_length` takes the
        // size from the row's header, where `length` would read all of the
        // text. This runs every few seconds under the `run` command.
        let db = open(&path)?;
        let mut sessions = db.prepare(
            "SELECT id, directory, \
                 max(time_updated, (SELECT coalesce(max(time_updated), 0) FROM message \
                                    WHERE session_id = s.id)), \
                 (SELECT coalesce(sum(octet_length(data)), 0) FROM message WHERE session_id = s.id) + \
                 (SELECT coalesce(sum(octet_length(data)), 0) FROM part WHERE session_id = s.id) \
             FROM session s WHERE parent_id IS NULL",
        )?;
        let sessions = sessions.query_map([], |row| {
            let id: String = row.get(0)?;
            let directory: String = row.get(1)?;
            Ok(Session {
                id: clean(&id),
                native_id: id,
                project: directory.replace(|c: char| !c.is_ascii_alphanumeric(), "-"),
                path: path.clone(),
                size: row.get::<_, i64>(3)?.unsigned_abs(),
                modified: UNIX_EPOCH + Duration::from_millis(row.get::<_, i64>(2)?.unsigned_abs()),
            })
        })?;
        Ok(sessions.collect::<Result<_, _>>()?)
    }

    fn content(&self, session: &Session) -> Content {
        Content::Records(Box::new(Messages {
            path: session.path.clone(),
            session_id: session.native_id.clone(),
            now: SystemTime::now(),
        }))
    }
}

fn open(path: &Path) -> anyhow::Result<Connection> {
    // OpenCode can be running, and this never writes.
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(path, flags).with_context(|| format!("opening {}", path.display()))
}

/// The messages of one session, each a record with its parts.
struct Messages {
    path: PathBuf,
    session_id: String,
    now: SystemTime,
}

struct Message {
    id: String,
    time_created: i64,
    time_updated: i64,
    data: String,
}

impl Records for Messages {
    fn after(&self, cursor: Option<&str>) -> anyhow::Result<Batch> {
        let mut db = open(&self.path)?;
        // One view of the database, though OpenCode may write to it.
        let db = db.transaction()?;
        let mut messages = db
            .prepare(
                "SELECT id, time_created, time_updated, data FROM message \
                 WHERE session_id = ? AND id > ? ORDER BY id",
            )?
            .query_map([self.session_id.as_str(), cursor.unwrap_or("")], |row| {
                Ok(Message {
                    id: row.get(0)?,
                    time_created: row.get(1)?,
                    time_updated: row.get(2)?,
                    data: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let is_waiting = match messages.last() {
            Some(last) => !self.is_finished(last)?,
            None => false,
        };
        if is_waiting {
            messages.pop();
        }
        let mut parts = db.prepare(
            "SELECT id, time_created, time_updated, data FROM part WHERE message_id = ? ORDER BY id",
        )?;
        let mut records = Vec::new();
        for message in messages {
            let mut bytes = Vec::new();
            // What says most of the session, such as its title, comes to be
            // known later, so the session goes with each push.
            if records.is_empty() {
                let session = db.query_row(
                    "SELECT * FROM session WHERE id = ?",
                    [&self.session_id],
                    session_line,
                )?;
                add_line(&mut bytes, &session);
            }
            let line = row_line(
                "message",
                json!({"id": message.id, "session_id": self.session_id,
                       "time_created": message.time_created,
                       "time_updated": message.time_updated}),
                &message.data,
            )?;
            add_line(&mut bytes, &line);
            let mut rows = parts.query([&message.id])?;
            while let Some(part) = rows.next()? {
                let line = row_line(
                    "part",
                    json!({"id": part.get::<_, String>(0)?, "message_id": message.id,
                           "session_id": self.session_id,
                           "time_created": part.get::<_, i64>(1)?,
                           "time_updated": part.get::<_, i64>(2)?}),
                    &part.get::<_, String>(3)?,
                )?;
                add_line(&mut bytes, &line);
            }
            records.push(Record {
                bytes,
                cursor: message.id,
            });
        }
        Ok(Batch {
            records,
            is_waiting,
        })
    }
}

impl Messages {
    /// Whether the last message of the session will not change again. A
    /// prompt gets its parts just after it is made, and is finished when a
    /// response follows.
    fn is_finished(&self, last: &Message) -> anyhow::Result<bool> {
        let data: Value = serde_json::from_str(&last.data)
            .with_context(|| format!("reading message {}", last.id))?;
        let is_complete = data
            .pointer("/time/completed")
            .is_some_and(|t| !t.is_null());
        let updated = UNIX_EPOCH + Duration::from_millis(last.time_updated.unsigned_abs());
        let age = self.now.duration_since(updated).unwrap_or_default();
        Ok(is_complete || age > GIVEN_UP)
    }
}

/// Every column of a session, whichever this version of OpenCode has.
fn session_line(row: &Row) -> rusqlite::Result<String> {
    let mut line = Map::from_iter([("type".to_string(), json!("session"))]);
    for (i, name) in row.as_ref().column_names().enumerate() {
        let value = match row.get_ref(i)? {
            ValueRef::Integer(n) => n.into(),
            ValueRef::Real(n) => n.into(),
            ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
            ValueRef::Null | ValueRef::Blob(_) => Value::Null,
        };
        line.insert(name.to_string(), value);
    }
    Ok(Value::Object(line).to_string())
}

/// A row as a line. `data` goes in as it is stored.
fn row_line(kind: &str, columns: Value, data: &str) -> anyhow::Result<String> {
    let data: &RawValue = serde_json::from_str(data).context("reading the data of a row")?;
    let columns = columns.to_string();
    let columns = columns.trim_start_matches('{').trim_end_matches('}');
    Ok(format!(
        r#"{{"type":"{kind}",{columns},"data":{}}}"#,
        data.get()
    ))
}

/// JSON has a line break only between tokens, where a space means the same.
fn add_line(bytes: &mut Vec<u8>, line: &str) {
    bytes.extend(line.bytes().map(|b| match b {
        b'\n' | b'\r' => b' ',
        b => b,
    }));
    bytes.push(b'\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = "
        CREATE TABLE session (id TEXT, parent_id TEXT, directory TEXT, title TEXT,
                              time_created INTEGER, time_updated INTEGER);
        CREATE TABLE message (id TEXT, session_id TEXT, time_created INTEGER,
                              time_updated INTEGER, data TEXT);
        CREATE TABLE part (id TEXT, message_id TEXT, session_id TEXT, time_created INTEGER,
                           time_updated INTEGER, data TEXT);
        INSERT INTO session VALUES ('ses_1', NULL, '/home/ada/my app', 'First', 1, 2);
        INSERT INTO session VALUES ('ses_2', 'ses_1', '/home/ada', 'Sub', 1, 2);
    ";

    /// Add a message with one part. `completed` is a JSON value.
    fn add(db: &Connection, id: &str, role: &str, updated: i64, completed: &str) {
        let data = format!(r#"{{"role":"{role}", "time":{{"completed":{completed}}}}}"#);
        db.execute(
            "INSERT INTO message VALUES (?1, 'ses_1', 1, ?2, ?3)",
            (id, updated, data),
        )
        .unwrap();
        db.execute(
            "INSERT INTO part VALUES ('prt_' || ?1, ?1, 'ses_1', 1, 1, ?2)",
            (id, "{\"type\":\"text\",\n \"text\":\"1.50\\n\"}"),
        )
        .unwrap();
    }

    fn cursors(batch: &Batch) -> Vec<&str> {
        batch.records.iter().map(|r| r.cursor.as_str()).collect()
    }

    #[test]
    fn a_message_is_collected_once_when_it_is_finished() {
        let root = tempfile::tempdir().unwrap();
        let db = Connection::open(root.path().join("opencode.db")).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        add(&db, "msg_1", "user", 5000, "null");
        let mut sessions = OpenCode.sessions(root.path()).unwrap();
        assert_eq!(sessions.len(), 1);
        let session = sessions.remove(0);
        assert_eq!(session.id, "ses_1");
        assert_eq!(session.project, "-home-ada-my-app");
        assert_eq!(session.modified, UNIX_EPOCH + Duration::from_secs(5));

        let at = |seconds| Messages {
            path: session.path.clone(),
            session_id: session.native_id.clone(),
            now: UNIX_EPOCH + Duration::from_secs(seconds),
        };
        let nothing_yet = Batch {
            records: Vec::new(),
            is_waiting: true,
        };
        assert_eq!(at(6).after(None).unwrap(), nothing_yet);
        add(&db, "msg_2", "assistant", 6000, "null");
        assert_eq!(cursors(&at(7).after(None).unwrap()), ["msg_1"]);
        assert_eq!(at(7).after(Some("msg_1")).unwrap(), nothing_yet);
        let late = 7 + GIVEN_UP.as_secs();
        assert_eq!(cursors(&at(late).after(Some("msg_1")).unwrap()), ["msg_2"]);
        db.execute("DELETE FROM message WHERE id = 'msg_2'", [])
            .unwrap();
        add(&db, "msg_3", "assistant", 8000, "8000");
        let batch = at(9).after(None).unwrap();
        assert_eq!(cursors(&batch), ["msg_1", "msg_3"]);
        assert!(!batch.is_waiting);

        let first = String::from_utf8(batch.records.first().unwrap().bytes.clone()).unwrap();
        let lines: Vec<&str> = first.lines().collect();
        let [session, message, part] = lines.as_slice() else {
            panic!("{first}");
        };
        let session: Value = serde_json::from_str(session).unwrap();
        assert_eq!(session.get("title"), Some(&json!("First")));
        assert!(message.contains(r#""id":"msg_1""#) && message.contains(r#""role":"user""#));
        // As stored, but for the line break between tokens
        assert!(
            part.ends_with(r#""data":{"type":"text",  "text":"1.50\n"}}"#),
            "{part}"
        );
    }
}

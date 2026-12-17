//! A server for tests, which keeps sessions in memory and takes them as
//! the Gage server does.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::client::Client;
use crate::collect::{Batch, Collector, Content, Record, Records, Session};
use crate::wire::{Attrs, Held};

/// The one secret the server accepts.
pub const SECRET: &str = "s3cret";

/// The GitHub token the server gives [`SECRET`] for.
pub const GITHUB_TOKEN: &str = "good";

/// The code of an approval in a browser that the server gives [`SECRET`] for.
pub const BROWSER_CODE: &str = "c0de";

#[derive(Default)]
struct State {
    sessions: BTreeMap<(String, String), (Attrs, Vec<u8>)>,
    requests: usize,
    answer: Option<u16>,
    accepts_zstd: bool,
    /// The number of the last deletion.
    deletion: i64,
    /// How many bytes of content arrived, as they were sent.
    received: usize,
}

pub struct FakeServer {
    url: String,
    state: Arc<Mutex<State>>,
}

impl FakeServer {
    /// Serve on a free local port for the life of the test process.
    pub fn start() -> Self {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let state = Arc::new(Mutex::new(State {
            accepts_zstd: true,
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut state = shared.lock().unwrap();
                let (status, body) = answer(&mut state, &mut request);
                let mut headers = Vec::new();
                if state.accepts_zstd && request.url().ends_with("/sessions") {
                    headers.push(Header::from_bytes("Accept-Encoding", "zstd").unwrap());
                }
                let deletion = state.deletion.to_string();
                headers.push(Header::from_bytes("Gage-Deletion", deletion).unwrap());
                drop(state);
                let response = Response::new(
                    status.into(),
                    headers,
                    Cursor::new(body.clone()),
                    Some(body.len()),
                    None,
                );
                request.respond(response).unwrap();
            }
        });
        Self { url, state }
    }

    pub fn client(&self) -> Client {
        Client::new(&self.url)
    }

    /// Answer every request with this status, or as usual again.
    pub fn answer_all_with(&self, status: Option<u16>) {
        self.state().answer = status;
    }

    /// Take compressed content and say so, or be a server that does not
    /// know of it and stores what it gets as it is.
    pub fn accept_zstd(&self, accepts: bool) {
        self.state().accepts_zstd = accepts;
    }

    /// How many bytes of content arrived, as they were sent.
    pub fn received(&self) -> usize {
        self.state().received
    }

    /// How many requests there were.
    pub fn requests(&self) -> usize {
        self.state().requests
    }

    pub fn content(&self, session_type: &str, id: &str) -> Option<Vec<u8>> {
        let key = (session_type.to_string(), id.to_string());
        self.state().sessions.get(&key).map(|(_, c)| c.clone())
    }

    /// Drop what follows the first `size` bytes of every session.
    pub fn truncate_all(&self, size: usize) {
        for (_, content) in self.state().sessions.values_mut() {
            content.truncate(size);
        }
    }

    /// Lose every session, as a server that was restored can.
    pub fn delete_all(&self) {
        self.state().sessions.clear();
    }

    /// Delete the user's data, as they can in a browser.
    pub fn delete_data(&self) {
        let mut state = self.state();
        state.sessions.clear();
        state.deletion += 1;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

fn answer(state: &mut State, request: &mut Request) -> (u16, Vec<u8>) {
    state.requests += 1;
    let mut body = Vec::new();
    request.as_reader().read_to_end(&mut body).unwrap();
    if let Some(status) = state.answer {
        return (status, Vec::new());
    }
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let query: BTreeMap<&str, &str> = query.split('&').filter_map(|q| q.split_once('=')).collect();
    let path: Vec<&str> = path.split('/').skip(2).collect();
    if (request.method(), path.as_slice()) == (&Method::Post, &["auth"]) {
        let login: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let is_good = login["github_token"] == GITHUB_TOKEN
            || (login["code"] == BROWSER_CODE && login["verifier"].is_string());
        return if is_good {
            ok(json!({"login": "octocat", "secret": SECRET}))
        } else {
            (401, Vec::new())
        };
    }
    let is_authorized = request
        .headers()
        .iter()
        .any(|h| h.field.equiv("Authorization") && h.value.as_str() == format!("Bearer {SECRET}"));
    if !is_authorized {
        return (401, Vec::new());
    }
    let known = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Gage-Deletion"))
        .map(|h| h.value.as_str().parse::<i64>().unwrap());
    if known.is_some_and(|known| known < state.deletion) {
        return (412, Vec::new());
    }
    let key = |session_type: &str, id: &str| (session_type.to_string(), id.to_string());
    match (request.method(), path.as_slice()) {
        (Method::Get, ["auth"]) => ok(json!({"login": "octocat"})),
        (Method::Delete, ["data"]) => {
            let sessions = state.sessions.len();
            state.sessions.clear();
            state.deletion += 1;
            ok(json!({"sessions": sessions}))
        }
        (Method::Get, ["sessions"]) => {
            let held: Vec<Held> = state
                .sessions
                .iter()
                .map(|((_, id), (attrs, content))| Held {
                    id: id.clone(),
                    size: content.len() as u64,
                    attrs: attrs.clone(),
                })
                .collect();
            ok(json!(held))
        }
        (Method::Put, [_, session_type, id]) => {
            let attrs: Attrs = serde_json::from_slice(&body).unwrap();
            assert_eq!(attrs.session_type, *session_type);
            let (held, content) = state
                .sessions
                .entry(key(session_type, id))
                .or_insert_with(|| (attrs.clone(), Vec::new()));
            *held = attrs;
            if query["restart"] == "true" {
                content.clear();
            }
            (204, Vec::new())
        }
        (Method::Patch, [_, session_type, id, "content"]) => {
            let Some((attrs, content)) = state.sessions.get_mut(&key(session_type, id)) else {
                return (404, Vec::new());
            };
            if query["offset"] != content.len().to_string() {
                return (409, json!({"size": content.len()}).to_string().into());
            }
            state.received += body.len();
            let is_compressed = request
                .headers()
                .iter()
                .any(|h| h.field.equiv("Content-Encoding") && h.value.as_str() == "zstd");
            if is_compressed && state.accepts_zstd {
                body = zstd::decode_all(&body[..]).unwrap();
            }
            content.extend(body);
            if let Some(cursor) = query.get("cursor") {
                attrs.cursor = Some(cursor.to_string());
            }
            ok(json!({"size": content.len()}))
        }
        _ => (404, Vec::new()),
    }
}

fn ok(body: serde_json::Value) -> (u16, Vec<u8>) {
    (200, body.to_string().into())
}

/// An agent with one session of two records, where the second is finished
/// some time after the session last changed.
#[derive(Debug)]
pub struct Waiting {
    is_finished: AtomicBool,
}

impl Waiting {
    pub fn new() -> &'static Self {
        Box::leak(Box::new(Self {
            is_finished: AtomicBool::new(false),
        }))
    }

    pub fn finish(&self) {
        self.is_finished.store(true, Ordering::Relaxed);
    }

    pub fn start_again(&self) {
        self.is_finished.store(false, Ordering::Relaxed);
    }
}

impl Collector for Waiting {
    fn session_type(&self) -> &'static str {
        "waiting"
    }

    fn content_format(&self) -> &'static str {
        "waiting 1"
    }

    fn default_root(&self) -> Option<PathBuf> {
        None
    }

    fn sessions(&self, _root: &Path) -> anyhow::Result<Vec<Session>> {
        Ok(vec![Session {
            id: "ses_1".to_string(),
            native_id: "ses_1".to_string(),
            project: "p".to_string(),
            path: PathBuf::from("/x"),
            size: 2,
            modified: UNIX_EPOCH + Duration::from_secs(1),
        }])
    }

    fn content(&self, _session: &Session) -> Content {
        Content::Records(Box::new(WaitingRecords {
            is_finished: self.is_finished.load(Ordering::Relaxed),
        }))
    }
}

struct WaitingRecords {
    is_finished: bool,
}

impl Records for WaitingRecords {
    fn after(&self, cursor: Option<&str>) -> anyhow::Result<Batch> {
        let names = if self.is_finished {
            &["1", "2"][..]
        } else {
            &["1"]
        };
        Ok(Batch {
            records: names
                .iter()
                .filter(|name| cursor.is_none_or(|cursor| **name > cursor))
                .map(|name| Record {
                    bytes: name.as_bytes().to_vec(),
                    cursor: name.to_string(),
                })
                .collect(),
            is_waiting: !self.is_finished,
        })
    }
}

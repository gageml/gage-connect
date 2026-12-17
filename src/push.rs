//! Sending sessions to the server.

use std::cell::Cell;
use std::fmt::{self, Display, Formatter};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use ureq::Body;
use ureq::http::{HeaderMap, Response, header};

use crate::client::{Client, not_logged_in};
use crate::cmd_sessions::human_size;
use crate::collect::{Batch, Content, Records, Session, Source};
use crate::wire::{Attrs, Held, MAX_CHUNK, Size};

/// This site, as it sends sessions to the server.
pub struct Site<'a> {
    client: &'a Client,
    secret: &'a str,
    name: &'a str,
    /// The address of the user's sessions.
    url: String,
    /// Whether the server said, when last asked for what it holds, that
    /// content may be sent compressed. One that does not say so may store
    /// compressed bytes as the session.
    accepts_zstd: Cell<bool>,
    /// The deletion of the user's data that this computer knows of. It is
    /// sent along, so that the server refuses what would bring back data
    /// that was deleted since. `None` until a server said which is the last.
    deletion: Cell<Option<i64>>,
}

/// The header with the number of a deletion. A later one has a higher number.
const DELETION: &str = "Gage-Deletion";

/// The zstd level of content that is sent.
const LEVEL: i32 = 3;

/// What a push did.
#[derive(Debug, PartialEq)]
pub enum Pushed {
    /// The server already had the whole session.
    Current,
    /// As `Current`, or bytes were sent, and the session has more that is
    /// not finished.
    Waiting(Sent),
    /// The server had the whole session under an earlier name of this
    /// site, and now has it under the present one.
    Relabeled,
    Sent(Sent),
}

/// What the server has of a session, against the session as it is now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Standing {
    /// A push would do nothing.
    Current,
    /// The server has an earlier state of it or a part, or has it under an
    /// earlier name of this site. This many bytes are to be sent, when
    /// that is known without reading the session.
    Behind(Option<u64>),
    /// The server has nothing of it.
    NotSent(Option<u64>),
}

/// How `session` stands with the server, which has `held` of it, for the
/// site named `site`. This reads nothing of the session.
pub fn standing(source: &Source, session: &Session, held: Option<&Held>, site: &str) -> Standing {
    // A time before 1970 fails a push, so no session the server holds has
    // the zero that stands for it here.
    let native_mtime = millis(session.modified).unwrap_or_default();
    match source.content(session) {
        Content::File(_) => {
            let size = session.size;
            let from = match plan(held, site, native_mtime, size) {
                Plan::Nothing => return Standing::Current,
                Plan::Relabel => size,
                Plan::Start { .. } => 0,
                Plan::Extend { from } | Plan::Resume { from } => from,
            };
            let left = Some(size.saturating_sub(from));
            match held {
                Some(_) => Standing::Behind(left),
                None => Standing::NotSent(left),
            }
        }
        // The size of what the agent keeps is not that of the records.
        Content::Records(_) => match held {
            Some(held) if has_records(held, site, native_mtime) => Standing::Current,
            Some(_) => Standing::Behind(None),
            None => Standing::NotSent(None),
        },
    }
}

/// Whether the server has every record of a session that was last modified
/// at `native_mtime`.
fn has_records(held: &Held, site: &str, native_mtime: i64) -> bool {
    held.attrs.site == site && held.is_whole() && held.attrs.native_mtime == native_mtime
}

/// How much content was sent.
#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    /// The size of the content as it is in the session.
    pub bytes: u64,
    /// The size of what went to the server for it, which differs when the
    /// content was compressed.
    pub transferred: u64,
}

impl Display for Sent {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(&human_size(self.bytes))?;
        if self.transferred != self.bytes {
            write!(f, " ({} compressed)", human_size(self.transferred))?;
        }
        Ok(())
    }
}

/// Why a request or a push failed, by what can be done about it.
#[derive(Debug)]
pub enum Error {
    /// The server does not accept this computer's login. No request will
    /// work until the user logs in.
    NotLoggedIn(String),
    /// The user's data was deleted, and this computer did not know of it.
    /// Nothing is sent until the user says to.
    Deleted,
    /// The server cannot be reached for now.
    Unavailable(anyhow::Error),
    /// It failed for this session, and others may work.
    Session(anyhow::Error),
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::NotLoggedIn(server) => f.write_str(&not_logged_in(server)),
            Self::Deleted => f.write_str(DELETED),
            Self::Unavailable(e) | Self::Session(e) => write!(f, "{e:#}"),
        }
    }
}

/// What to say when data was deleted.
pub const DELETED: &str = "Your data was deleted from Gage, so nothing is copied. \
                           To copy sessions again, run: gage-connect resume";

impl std::error::Error for Error {}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Self::Session(e)
    }
}

impl<'a> Site<'a> {
    /// `deletion` is the one this computer knows of, when it knows any.
    pub fn new(client: &'a Client, secret: &'a str, name: &'a str, deletion: Option<i64>) -> Self {
        Self {
            client,
            secret,
            name,
            url: client.url("sessions"),
            accepts_zstd: Cell::new(false),
            deletion: Cell::new(deletion),
        }
    }

    /// The deletion this computer knows of now.
    pub fn deletion(&self) -> Option<i64> {
        self.deletion.get()
    }

    /// The sessions the server holds for the user, from every site. Content
    /// is sent compressed only after this has found that the server takes
    /// it.
    pub fn held(&self) -> Result<Vec<Held>, Error> {
        let request = self.client.agent().get(&self.url);
        let response = request.header("Authorization", self.bearer()).call();
        let mut response = self.checked(response)?;
        self.accepts_zstd.set(accepts_zstd(response.headers()));
        if let Some(last) = deletion(response.headers()) {
            match self.deletion.get() {
                Some(known) if known < last => return Err(Error::Deleted),
                // A server restored from a backup may not know the last one.
                Some(_) => {}
                None => self.deletion.set(Some(last)),
            }
        }
        // The default limit on an answer would stop a user with many
        // sessions.
        response
            .body_mut()
            .with_config()
            .limit(u64::MAX)
            .read_json()
            .context("reading the list of sessions")
            .map_err(Error::Unavailable)
    }

    /// Send what the server lacks of `session`. `held` is what the server
    /// has of it, and is kept up to date with each request that succeeds,
    /// so it is right for the next push also when this one fails.
    pub fn push(
        &self,
        source: &Source,
        session: &Session,
        held: &mut Option<Held>,
    ) -> Result<Pushed, Error> {
        match source.content(session) {
            Content::File(path) => self.push_file(source, session, &path, held),
            Content::Records(records) => self.push_records(source, session, &*records, held),
        }
    }

    /// Send the records that follow those the server has.
    fn push_records(
        &self,
        source: &Source,
        session: &Session,
        records: &dyn Records,
        held: &mut Option<Held>,
    ) -> Result<Pushed, Error> {
        let native_mtime = millis(session.modified)?;
        if held
            .as_ref()
            .is_some_and(|h| has_records(h, self.name, native_mtime))
        {
            return Ok(Pushed::Current);
        }
        let is_current = held
            .as_ref()
            .is_some_and(|h| h.attrs.site == self.name && h.is_whole());
        let cursor = held.as_ref().and_then(|h| h.attrs.cursor.clone());
        let Batch {
            records,
            is_waiting,
        } = records.after(cursor.as_deref())?;
        let size = held.as_ref().map_or(0, |h| h.size);
        let added: u64 = records.iter().map(|r| r.bytes.len() as u64).sum();
        if added == 0 && (held.is_none() || is_current) {
            return Ok(if is_waiting {
                Pushed::Waiting(Sent::default())
            } else {
                Pushed::Current
            });
        }
        // A session that is whole with the time it has now is not looked at
        // again. One that has more to come is given an earlier time, since
        // what is left can become finished without a change to the session.
        let native_mtime = native_mtime - i64::from(is_waiting);
        let mut attrs = self.attrs(source, session, native_mtime, size + added);
        attrs.cursor = cursor;
        self.put(&session.id, attrs, false, held)?;
        let mut sent = Sent::default();
        let mut chunk = Vec::new();
        let mut records = records.into_iter().peekable();
        while let Some(record) = records.next() {
            chunk.extend(record.bytes);
            let is_full = records
                .peek()
                .is_none_or(|next| chunk.len() + next.bytes.len() > MAX_CHUNK);
            if is_full {
                self.append(held, Some(record.cursor), &chunk, &mut sent)?;
                chunk.clear();
            }
        }
        Ok(if is_waiting {
            Pushed::Waiting(sent)
        } else if added == 0 {
            Pushed::Relabeled
        } else {
            Pushed::Sent(sent)
        })
    }

    fn push_file(
        &self,
        source: &Source,
        session: &Session,
        path: &Path,
        held: &mut Option<Held>,
    ) -> Result<Pushed, Error> {
        let reading = || format!("reading {}", path.display());
        let mut file = File::open(path).with_context(reading)?;
        // The session sent is the file as it is now. What is written to it
        // from here on is for a later push.
        let metadata = file.metadata().with_context(reading)?;
        let native_mtime = millis(metadata.modified().with_context(reading)?)?;
        let native_size = metadata.len();

        let plan = plan(held.as_ref(), self.name, native_mtime, native_size);
        if plan == Plan::Nothing {
            return Ok(Pushed::Current);
        }
        if !matches!(plan, Plan::Resume { .. }) {
            let restart = plan == (Plan::Start { restart: true });
            let attrs = self.attrs(source, session, native_mtime, native_size);
            self.put(&session.id, attrs, restart, held)?;
        }
        if plan == Plan::Relabel {
            return Ok(Pushed::Relabeled);
        }
        let start = match plan {
            Plan::Extend { from } | Plan::Resume { from } => from,
            Plan::Nothing | Plan::Relabel | Plan::Start { .. } => 0,
        };
        file.seek(SeekFrom::Start(start)).with_context(reading)?;
        let mut content = file.take(native_size - start);
        let mut sent = Sent::default();
        let mut offset = start;
        while offset < native_size {
            let mut chunk = Vec::new();
            content
                .by_ref()
                .take(MAX_CHUNK as u64)
                .read_to_end(&mut chunk)
                .with_context(reading)?;
            if chunk.is_empty() {
                return Err(anyhow!("{} became shorter while it was read", path.display()).into());
            }
            offset = self.append(held, None, &chunk, &mut sent)?;
        }
        Ok(Pushed::Sent(sent))
    }

    fn attrs(
        &self,
        source: &Source,
        session: &Session,
        native_mtime: i64,
        native_size: u64,
    ) -> Attrs {
        Attrs {
            session_type: source.collector.session_type().to_string(),
            content_format: source.collector.content_format().to_string(),
            site: self.name.to_string(),
            source: source.url(),
            native_id: session.native_id.clone(),
            project: session.project.clone(),
            native_mtime,
            native_size,
            cursor: None,
        }
    }

    /// Create the session on the server or replace its attributes. With
    /// `restart`, the server drops the content it has.
    fn put(
        &self,
        id: &str,
        attrs: Attrs,
        restart: bool,
        held: &mut Option<Held>,
    ) -> Result<(), Error> {
        let url = format!("{}/{}/{id}", self.url, attrs.session_type);
        let mut request = self.client.agent().put(url);
        request = request
            .query("restart", restart.to_string())
            .header("Authorization", self.bearer());
        if let Some(deletion) = self.deletion.get() {
            request = request.header(DELETION, deletion.to_string());
        }
        self.checked(request.send_json(&attrs))?;
        let size = match held {
            Some(held) if !restart => held.size,
            _ => 0,
        };
        *held = Some(Held {
            id: id.to_string(),
            size,
            attrs,
        });
        Ok(())
    }

    /// Send content that goes at the end of what the server has. Returns
    /// how much of the session the server then has, and adds to `sent`.
    /// Sizes are of the content before it is compressed.
    fn append(
        &self,
        held: &mut Option<Held>,
        cursor: Option<String>,
        content: &[u8],
        sent: &mut Sent,
    ) -> Result<u64, Error> {
        let held = held
            .as_mut()
            .expect("a session should be put before content is added");
        let url = format!(
            "{}/{}/{}/content",
            self.url, held.attrs.session_type, held.id
        );
        let mut request = self.client.agent().patch(url);
        request = request.query("offset", held.size.to_string());
        if let Some(cursor) = &cursor {
            request = request.query("cursor", cursor);
        }
        request = request
            .header("Authorization", self.bearer())
            .header("Content-Type", "application/octet-stream");
        if let Some(deletion) = self.deletion.get() {
            request = request.header(DELETION, deletion.to_string());
        }
        let (response, transferred) = if self.accepts_zstd.get() {
            let body = zstd::bulk::compress(content, LEVEL).context("compressing content")?;
            request = request.header("Content-Encoding", "zstd");
            (request.send(&body), body.len())
        } else {
            (request.send(content), content.len())
        };
        let size: Size = self
            .checked(response)?
            .body_mut()
            .read_json()
            .context("reading the answer to sent content")
            .map_err(Error::Unavailable)?;
        let expected = held.size + content.len() as u64;
        if size.size != expected {
            // As when the server was replaced by one that does not know of
            // compressed content, and stored it as it was sent.
            return Err(anyhow!(
                "{} has {} bytes of the session where {expected} were expected",
                self.client.server(),
                size.size
            )
            .into());
        }
        sent.bytes += content.len() as u64;
        sent.transferred += transferred as u64;
        held.size = size.size;
        if cursor.is_some() {
            held.attrs.cursor = cursor;
        }
        Ok(size.size)
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.secret)
    }

    /// The response, when it is a success.
    fn checked(
        &self,
        response: Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, Error> {
        let server = self.client.server();
        let mut response = response
            .with_context(|| format!("{server} did not answer"))
            .map_err(Error::Unavailable)?;
        let status = response.status().as_u16();
        match status {
            200..=299 => Ok(response),
            401 => Err(Error::NotLoggedIn(server.to_string())),
            412 => Err(Error::Deleted),
            // Too many requests, or an answer of a proxy whose server is
            // down. A proxy's page says nothing more to the user.
            429 | 502..=504 | 520..=530 => {
                Err(Error::Unavailable(anyhow!("{server} answered {status}")))
            }
            _ => {
                let reason = response
                    .body_mut()
                    .read_to_string()
                    .with_context(|| format!("reading why {server} answered {status}"))?;
                Err(anyhow!("{server} answered {status} {reason}").into())
            }
        }
    }
}

/// Whether the headers of an answer say that the server takes content
/// compressed with zstd.
fn accepts_zstd(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|name| name.trim().eq_ignore_ascii_case("zstd"))
}

/// The last deletion of the user's data, when the server says it.
fn deletion(headers: &HeaderMap) -> Option<i64> {
    headers.get(DELETION)?.to_str().ok()?.parse().ok()
}

fn millis(time: SystemTime) -> anyhow::Result<i64> {
    let since = time
        .duration_since(UNIX_EPOCH)
        .context("a session was modified before 1970")?;
    Ok(since.as_millis() as i64)
}

/// What a push of a file has to do.
#[derive(Debug, PartialEq)]
enum Plan {
    Nothing,
    /// Say which site the session is at, and send no content.
    Relabel,
    /// Send the session from its beginning.
    Start {
        restart: bool,
    },
    /// Say how the session is now, and send what was added.
    Extend {
        from: u64,
    },
    /// Send the rest of what an earlier push began.
    Resume {
        from: u64,
    },
}

/// Compare a session file with what the server holds of it. As in Gage,
/// the size and the modification time tell whether the file changed. A
/// file that grew is taken to have been added to, which is how an agent
/// writes its sessions, and any other change is a rewrite.
///
/// Another site's name on the session means that this site was renamed or
/// that the session was copied between computers. A copy that differs
/// replaces the one held only when it is longer, and then in full, since
/// the two may have parted.
fn plan(held: Option<&Held>, site: &str, native_mtime: i64, native_size: u64) -> Plan {
    let Some(held) = held else {
        return Plan::Start { restart: false };
    };
    let same_site = held.attrs.site == site;
    let same_file =
        (held.attrs.native_mtime, held.attrs.native_size) == (native_mtime, native_size);
    if same_file {
        match held.size {
            size if size > native_size => Plan::Start { restart: true },
            size if size == native_size && same_site => Plan::Nothing,
            size if size == native_size => Plan::Relabel,
            from if same_site => Plan::Resume { from },
            from => Plan::Extend { from },
        }
    } else if !same_site {
        if native_size > held.attrs.native_size {
            Plan::Start { restart: true }
        } else {
            Plan::Nothing
        }
    } else if native_size > held.attrs.native_size && held.size <= held.attrs.native_size {
        Plan::Extend { from: held.size }
    } else {
        Plan::Start { restart: true }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::collect;
    use crate::config::Config;
    use crate::fake_server::{FakeServer, SECRET, Waiting};

    const ID: &str = "dad2cbe4-bbf8-4166-a5b3-5d1827c0f475";

    /// Write the one session of a Claude source and find it.
    fn session(root: &Path, content: &[u8]) -> (Source, Session) {
        let project = root.join("projects/-home-ada");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(format!("{ID}.jsonl")), content).unwrap();
        let source = Source {
            name: "claude".to_string(),
            collector: collect::known(&Config::default()).0.remove(0).collector,
            root: root.to_path_buf(),
        };
        let session = source.sessions().unwrap().remove(0);
        (source, session)
    }

    /// What was sent, when the push was one that sent all there is.
    fn sent(pushed: Pushed) -> Sent {
        match pushed {
            Pushed::Sent(sent) => sent,
            other => panic!("{other:?}"),
        }
    }

    fn first(site: &Site) -> Option<Held> {
        site.held().unwrap().pop()
    }

    #[test]
    fn a_session_is_sent_then_only_what_changed() {
        let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
        let client = server.client();
        let site = Site::new(&client, SECRET, "ada@box", None);
        let push = |content: &[u8]| {
            let (source, session) = session(home.path(), content);
            let mut held = first(&site);
            let pushed = site.push(&source, &session, &mut held).unwrap();
            assert_eq!(server.content("claude", ID).unwrap(), content);
            // What is kept here is what the server has
            assert_eq!(held, first(&site));
            let again = site.push(&source, &session, &mut held).unwrap();
            assert_eq!(again, Pushed::Current);
            pushed
        };

        // More than two requests carry
        let mut content = vec![b'a'; MAX_CHUNK * 2 + 10];
        assert_eq!(sent(push(&content)).bytes, content.len() as u64);
        content.extend(b"more");
        assert_eq!(sent(push(&content)).bytes, 4);
        // Written again, shorter
        assert_eq!(sent(push(b"new")).bytes, 3);

        let attrs = first(&site).unwrap().attrs;
        assert_eq!(attrs.site, "ada@box");
        assert_eq!(attrs.project, "-home-ada");
        assert_eq!(attrs.content_format, "claude-jsonl 1");
        assert_eq!(attrs.source, format!("claude:{}", home.path().display()));
        assert_eq!(attrs.native_id, ID);
        assert_eq!(attrs.native_size, 3);
    }

    #[test]
    fn content_is_compressed_when_the_server_takes_it() {
        let content = b"0123456789".repeat(MAX_CHUNK / 5);
        let received = |accepts_zstd| {
            let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
            server.accept_zstd(accepts_zstd);
            let client = server.client();
            let site = Site::new(&client, SECRET, "ada@box", None);
            let (source, session) = session(home.path(), &content);
            let mut held = first(&site);
            let pushed = site.push(&source, &session, &mut held).unwrap();
            let sent = sent(pushed);
            assert_eq!(sent.bytes, content.len() as u64);
            assert_eq!(sent.transferred, server.received() as u64);
            assert_eq!(server.content("claude", ID).unwrap(), content);
            assert_eq!(held, first(&site));
            server.received()
        };
        assert_eq!(received(false), content.len());
        assert!(received(true) < content.len() / 100);
    }

    #[test]
    fn a_server_that_stores_compressed_bytes_is_noticed() {
        let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
        let client = server.client();
        let site = Site::new(&client, SECRET, "ada@box", None);
        let (source, session) = session(home.path(), &[b'a'; 1000]);
        let mut held = first(&site);
        server.accept_zstd(false);
        let result = site.push(&source, &session, &mut held);
        assert!(matches!(result, Err(Error::Session(_))), "{result:?}");
        assert_eq!(held.unwrap().size, 0);
    }

    #[test]
    fn the_compressed_size_is_shown_when_there_is_one() {
        let shown = |bytes, transferred| Sent { bytes, transferred }.to_string();
        assert_eq!(shown(12_000_000, 12_000_000), "12.0 MB");
        assert_eq!(shown(12_000_000, 7_900_000), "12.0 MB (7.9 MB compressed)");
    }

    #[test]
    fn zstd_is_found_among_the_accepted_encodings() {
        let accepts = |values: &[&'static str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(header::ACCEPT_ENCODING, value.parse().unwrap());
            }
            accepts_zstd(&headers)
        };
        assert!(accepts(&["zstd"]));
        assert!(accepts(&["gzip, ZSTD"]));
        assert!(accepts(&["gzip", "zstd"]));
        assert!(!accepts(&[]));
        assert!(!accepts(&["gzip"]));
        assert!(!accepts(&["zstd;q=0"]));
    }

    #[test]
    fn a_push_that_was_cut_off_resumes() {
        let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
        let client = server.client();
        let site = Site::new(&client, SECRET, "ada@box", None);
        let (source, session) = session(home.path(), b"0123456789");
        site.push(&source, &session, &mut None).unwrap();
        server.truncate_all(4);
        let pushed = site.push(&source, &session, &mut first(&site)).unwrap();
        assert_eq!(sent(pushed).bytes, 6);
        assert_eq!(server.content("claude", ID).unwrap(), b"0123456789");
    }

    #[test]
    fn the_standing_says_what_a_push_would_do() {
        let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
        let client = server.client();
        let site = Site::new(&client, SECRET, "box", None);
        let (source, found) = session(home.path(), b"0123456789");
        let standing_of =
            |session: &Session, name| standing(&source, session, first(&site).as_ref(), name);
        assert_eq!(standing_of(&found, "box"), Standing::NotSent(Some(10)));
        site.push(&source, &found, &mut None).unwrap();
        assert_eq!(standing_of(&found, "box"), Standing::Current);
        assert_eq!(standing_of(&found, "renamed"), Standing::Behind(Some(0)));
        let (_, longer) = session(home.path(), b"0123456789more");
        assert_eq!(standing_of(&longer, "box"), Standing::Behind(Some(4)));
        server.truncate_all(4);
        assert_eq!(standing_of(&found, "box"), Standing::Behind(Some(6)));
    }

    #[test]
    fn the_standing_of_records_has_no_size() {
        let (server, waiting) = (FakeServer::start(), Waiting::new());
        let client = server.client();
        let site = Site::new(&client, SECRET, "box", None);
        let source = Source {
            name: "waiting".to_string(),
            collector: waiting,
            root: "/x".into(),
        };
        let session = source.sessions().unwrap().remove(0);
        let standing = |held: &Option<Held>| standing(&source, &session, held.as_ref(), "box");
        let mut held = None;
        assert_eq!(standing(&held), Standing::NotSent(None));
        site.push(&source, &session, &mut held).unwrap();
        assert_eq!(standing(&held), Standing::Behind(None));
        waiting.finish();
        site.push(&source, &session, &mut held).unwrap();
        assert_eq!(standing(&held), Standing::Current);
    }

    #[test]
    fn a_renamed_site_keeps_its_sessions() {
        let (server, home) = (FakeServer::start(), tempfile::tempdir().unwrap());
        let client = server.client();
        let (source, session) = session(home.path(), b"0123456789");
        let mut held = None;
        Site::new(&client, SECRET, "ada@box", None)
            .push(&source, &session, &mut held)
            .unwrap();
        let site = Site::new(&client, SECRET, "box", None);
        let pushed = site.push(&source, &session, &mut held).unwrap();
        assert_eq!(pushed, Pushed::Relabeled);
        let held = first(&site).unwrap();
        assert_eq!((held.attrs.site.as_str(), held.size), ("box", 10));
    }

    #[test]
    fn the_plan_follows_what_the_server_holds() {
        let held = |site: &str, native_size, size| Held {
            id: "x".to_string(),
            size,
            attrs: Attrs {
                session_type: "claude".to_string(),
                content_format: "claude-jsonl 1".to_string(),
                site: site.to_string(),
                source: "claude:/x".to_string(),
                native_id: "x".to_string(),
                project: "p".to_string(),
                native_mtime: 1,
                native_size,
                cursor: None,
            },
        };
        let plan = |held: Held, mtime, size| plan(Some(&held), "box", mtime, size);
        let full = Plan::Start { restart: true };

        assert_eq!(plan(held("box", 10, 10), 1, 10), Plan::Nothing);
        assert_eq!(plan(held("box", 10, 4), 1, 10), Plan::Resume { from: 4 });
        assert_eq!(plan(held("box", 10, 10), 2, 15), Plan::Extend { from: 10 });
        assert_eq!(plan(held("box", 10, 4), 2, 15), Plan::Extend { from: 4 });
        assert_eq!(plan(held("box", 10, 10), 2, 10), full);
        assert_eq!(plan(held("box", 10, 10), 2, 5), full);

        assert_eq!(plan(held("old", 10, 10), 1, 10), Plan::Relabel);
        assert_eq!(plan(held("old", 10, 4), 1, 10), Plan::Extend { from: 4 });
        assert_eq!(plan(held("other", 10, 10), 2, 5), Plan::Nothing);
        assert_eq!(plan(held("other", 10, 10), 2, 10), Plan::Nothing);
        assert_eq!(plan(held("other", 10, 10), 2, 15), full);
    }
}

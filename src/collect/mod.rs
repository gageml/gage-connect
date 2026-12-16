//! Collecting sessions: finding those of the coding agents on this
//! computer, and reading what is to be sent of them.
//!
//! There is a [`Collector`] for each agent. It gives each session an id,
//! and content in a format that has a name. The server's indexer knows the
//! formats, and nothing of where sessions come from.

use std::env;
use std::ffi::OsString;
use std::fmt::Debug;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::Config;

mod claude;
pub mod codex;
mod opencode;
mod pi;

/// What is known of one coding agent and how it keeps its sessions.
pub trait Collector: Debug + Sync {
    /// The type of its sessions. This also names the agent in a source, as
    /// in `claude:/home/ada/.claude`.
    fn session_type(&self) -> &'static str;

    /// The layout of a session's content, as the server is told it.
    fn content_format(&self) -> &'static str;

    /// Where the agent keeps its files unless told otherwise, or `None`
    /// when the home directory is not known.
    fn default_root(&self) -> Option<PathBuf>;

    /// The sessions under `root`, in any order. There are none when it
    /// does not exist.
    fn sessions(&self, root: &Path) -> anyhow::Result<Vec<Session>>;

    /// How the content of a session is read.
    fn content(&self, session: &Session) -> Content;
}

/// The content of a session, by how it grows.
pub enum Content {
    /// A file that the agent only adds to.
    File(PathBuf),
    /// Records that are made from what the agent keeps.
    Records(Box<dyn Records>),
}

/// Content that the collector makes itself. A record is never sent again
/// once the server has it.
pub trait Records {
    /// The records that follow the one that `cursor` names, or all of them.
    fn after(&self, cursor: Option<&str>) -> anyhow::Result<Batch>;
}

#[derive(Debug, Default, PartialEq)]
pub struct Batch {
    pub records: Vec<Record>,
    /// Whether a record was left out because it is not finished. It can
    /// become finished by the passing of time alone, with no change to the
    /// session.
    pub is_waiting: bool,
}

#[derive(Debug, PartialEq)]
pub struct Record {
    pub bytes: Vec<u8>,
    /// Names this record in a later call of [`Records::after`].
    pub cursor: String,
}

/// The collectors, in the order their sources are listed.
const COLLECTORS: [&dyn Collector; 4] =
    [&claude::Claude, &codex::Codex, &opencode::OpenCode, &pi::Pi];

/// A place where sessions are found.
#[derive(Debug)]
pub struct Source {
    /// The name the user knows the source by: the agent's own for its
    /// default location, otherwise the one the config gives.
    pub name: String,
    pub collector: &'static dyn Collector,
    pub root: PathBuf,
}

/// One session, as it is found.
#[derive(Debug, PartialEq)]
pub struct Session {
    /// The agent's own id when that is unique. A name that a user chose can
    /// be used again, so the id then also has the time the session was
    /// created, which never changes.
    pub id: String,
    /// What the agent calls the session.
    pub native_id: String,
    /// The directory of the project, as a name.
    pub project: String,
    /// The file that holds the session, alone or with others.
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
}

impl Source {
    /// The source as it is spelled in the config, such as
    /// `claude:/home/ada/.claude`.
    pub fn url(&self) -> String {
        format!("{}:{}", self.collector.session_type(), self.root.display())
    }

    /// The sessions at this source, the latest modified first.
    pub fn sessions(&self) -> anyhow::Result<Vec<Session>> {
        let mut sessions = self.collector.sessions(&self.root)?;
        sessions.sort_by_key(|s| std::cmp::Reverse(s.modified));
        Ok(sessions)
    }

    pub fn content(&self, session: &Session) -> Content {
        self.collector.content(session)
    }
}

/// The known sources: each agent at its default location, then those the
/// config names. A location already listed is not listed again. The second
/// list holds the config's sources that this client cannot read.
pub fn known(config: &Config) -> (Vec<Source>, Vec<String>) {
    let mut sources: Vec<Source> = Vec::new();
    let mut unknown = Vec::new();
    for collector in COLLECTORS {
        if let Some(root) = collector.default_root() {
            sources.push(Source {
                name: collector.session_type().to_string(),
                collector,
                root,
            });
        }
    }
    for (name, value) in &config.native {
        let (session_type, path) = value.split_once(':').unwrap_or((value, ""));
        let found = COLLECTORS
            .into_iter()
            .find(|c| c.session_type() == session_type);
        let Some(collector) = found else {
            unknown.push(format!("{name} ({value})"));
            continue;
        };
        let root = match path {
            "" => collector.default_root(),
            path => Some(expand_home(path)),
        };
        if let Some(root) = root
            && !sources
                .iter()
                .any(|s| s.collector.session_type() == session_type && s.root == root)
        {
            sources.push(Source {
                name: name.clone(),
                collector,
                root,
            });
        }
    }
    (sources, unknown)
}

/// A session that is one file, at `<root>/<sessions>/<project>/<file>`.
struct SessionFile {
    path: PathBuf,
    /// The name of the directory that the file is in.
    project: String,
    /// The name of the file without `.jsonl`.
    stem: String,
    size: u64,
    modified: SystemTime,
}

/// The files that may be sessions in the project directories in `dir`.
fn session_files(dir: &Path) -> io::Result<Vec<SessionFile>> {
    let mut files = Vec::new();
    for project in entries(dir)? {
        let project_name = project.file_name().to_string_lossy().into_owned();
        // Gage runs its own agents in projects named this way. Their
        // sessions are not the user's.
        if project_name.contains("--gage-tmp-") || !project.path().is_dir() {
            continue;
        }
        for file in entries(&project.path())? {
            let name = file.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".jsonl")) else {
                continue;
            };
            let metadata = match fs::metadata(file.path()) {
                Ok(metadata) => metadata,
                // Removed since the directory was read
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if metadata.is_file() {
                files.push(SessionFile {
                    path: file.path(),
                    project: project_name.clone(),
                    stem: stem.to_string(),
                    size: metadata.len(),
                    modified: metadata.modified()?,
                });
            }
        }
    }
    Ok(files)
}

fn entries(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The directory that the environment variable `var` names, otherwise `dir`
/// in the home directory.
fn root_of(var: &str, dir: &str) -> Option<PathBuf> {
    set(var).map(PathBuf::from).or_else(|| in_home(dir))
}

fn in_home(dir: &str) -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("HOME")?).join(dir))
}

fn set(var: &str) -> Option<OsString> {
    env::var_os(var).filter(|v| !v.is_empty())
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "cf791f70-a777-460d-8250-d9bf35a538e1";

    fn write(root: &Path, path: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{}\n").unwrap();
    }

    #[test]
    fn only_claude_session_files_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, &format!("projects/-home-ada/{ID}.jsonl"));
        write(root, "projects/-home-ada/notes.jsonl");
        write(root, &format!("projects/-home-ada/{ID}.txt"));
        write(
            root,
            &format!("projects/-home-ada/{ID}/subagents/agent-1.jsonl"),
        );
        write(
            root,
            &format!("projects/-home-ada--gage-tmp-1-cwd/{ID}.jsonl"),
        );
        write(root, &format!("{ID}.jsonl"));
        let sessions = claude::Claude.sessions(root).unwrap();
        let [session] = sessions.as_slice() else {
            panic!("{sessions:?}");
        };
        assert_eq!(session.id, ID);
        assert_eq!(session.project, "-home-ada");
        assert_eq!(session.size, 3);
        let Content::File(path) = claude::Claude.content(session) else {
            panic!("a Claude session is a file");
        };
        assert_eq!(path, root.join(format!("projects/-home-ada/{ID}.jsonl")));
    }

    #[test]
    fn a_name_the_user_chose_for_a_pi_session_is_made_unique_by_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let times = ["2026-11-20T07-51-20-097Z", "2026-11-21T00-00-00-000Z"];
        let [first, second] = times;
        for (project, file) in [
            ("--a--", format!("{first}_{ID}")),
            ("--a--", format!("{first}_my review")),
            ("--b--", format!("{second}_my review")),
            ("--b--", "other".to_string()),
        ] {
            write(dir.path(), &format!("sessions/{project}/{file}.jsonl"));
        }
        let mut sessions = pi::Pi.sessions(dir.path()).unwrap();
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<_> = sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                ID,
                &format!("my-review-{first}"),
                &format!("my-review-{second}")
            ]
        );
        for session in &sessions {
            let Content::File(path) = pi::Pi.content(session) else {
                panic!("a Pi session is a file");
            };
            assert!(path.exists(), "{}", path.display());
        }
        assert_eq!(sessions.last().unwrap().native_id, "my review");
    }

    #[test]
    fn only_codex_sessions_that_a_person_started_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let id = |n: u32| format!("01a280bd-094b-7f20-911b-9ceeda8610c{n}");
        let write = |name: &str, content: &str| {
            let path = dir.path().join("sessions/2026/12/16").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        };
        let file = |n: u32| format!("rollout-2026-12-16T15-23-22-{}.jsonl", id(n));
        let first = |source: &str| {
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"/home/ada/my_app\"{source}}}}}\n"
            )
        };
        let by_user = first(",\"thread_source\":\"user\"");
        let user_path = write(&file(1), &by_user);
        write(&file(2), &first(""));
        write(&file(3), &first(",\"thread_source\":\"subagent\""));
        let unfinished = write(&file(4), by_user.trim_end());
        write(&format!("{}.zst", file(5)), &by_user);
        write("rollout-2026-12-16T15-23-22-notes.jsonl", &by_user);
        write(&format!("{}.jsonl", id(6)), &by_user);

        let found = || {
            let mut sessions = codex::Codex.sessions(dir.path()).unwrap();
            sessions.sort_by(|a, b| a.id.cmp(&b.id));
            sessions
        };
        let sessions = found();
        let ids: Vec<_> = sessions.iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, [id(1), id(2)]);
        assert_eq!(sessions[0].project, "-home-ada-my-app");
        assert_eq!(sessions[0].path, user_path);

        fs::write(unfinished, &by_user).unwrap();
        assert_eq!(found().len(), 3);
    }

    #[test]
    fn a_source_with_no_directory_has_no_sessions() {
        let dir = tempfile::tempdir().unwrap();
        for collector in COLLECTORS {
            let sessions = collector.sessions(&dir.path().join("none")).unwrap();
            assert_eq!(sessions, []);
        }
    }

    #[test]
    fn config_sources_follow_the_defaults_without_repeats() {
        let config: Config = toml::from_str(
            "[native]\ndefault = \"claude:\"\nwork = \"claude:/srv/claude\"\nold = \"other:/srv/other\"\n",
        )
        .unwrap();
        let (sources, unknown) = known(&config);
        let names: Vec<_> = sources.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["claude", "codex", "opencode", "pi", "work"]);
        assert_eq!(sources.last().unwrap().root, Path::new("/srv/claude"));
        assert_eq!(unknown, ["old (other:/srv/other)"]);
    }
}

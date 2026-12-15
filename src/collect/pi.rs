//! The collector of Pi sessions, each a file at
//! `sessions/<project>/<time>_<id>.jsonl`.
//!
//! The time is when the session was created, and is also in the session's
//! header. The id is a UUID unless the user chose one.

use std::path::{Path, PathBuf};

use crate::wire::{clean, is_uuid};

use super::{Collector, Content, Session, root_of, session_files};

#[derive(Debug)]
pub struct Pi;

impl Collector for Pi {
    fn session_type(&self) -> &'static str {
        "pi"
    }

    fn content_format(&self) -> &'static str {
        "pi-jsonl 1"
    }

    fn default_root(&self) -> Option<PathBuf> {
        root_of("PI_CODING_AGENT_DIR", ".pi/agent")
    }

    fn sessions(&self, root: &Path) -> anyhow::Result<Vec<Session>> {
        let files = session_files(&root.join("sessions"))?;
        Ok(files
            .into_iter()
            .filter_map(|file| {
                let (created, native_id) = file.stem.split_once('_')?;
                if native_id.is_empty() {
                    return None;
                }
                Some(Session {
                    id: session_id(created, native_id),
                    native_id: native_id.to_string(),
                    project: file.project,
                    path: file.path,
                    size: file.size,
                    modified: file.modified,
                })
            })
            .collect())
    }

    fn content(&self, session: &Session) -> Content {
        Content::File(session.path.clone())
    }
}

fn session_id(created: &str, native_id: &str) -> String {
    if is_uuid(native_id) {
        native_id.to_string()
    } else {
        clean(&format!("{native_id}-{created}"))
    }
}

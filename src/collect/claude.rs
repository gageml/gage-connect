//! The collector of Claude Code sessions, each a file at
//! `projects/<project>/<uuid>.jsonl`.

use std::path::{Path, PathBuf};

use crate::wire::is_uuid;

use super::{Collector, Content, Session, root_of, session_files};

#[derive(Debug)]
pub struct Claude;

impl Collector for Claude {
    fn session_type(&self) -> &'static str {
        "claude"
    }

    fn content_format(&self) -> &'static str {
        "claude-jsonl 1"
    }

    fn default_root(&self) -> Option<PathBuf> {
        root_of("CLAUDE_CONFIG_DIR", ".claude")
    }

    fn sessions(&self, root: &Path) -> anyhow::Result<Vec<Session>> {
        let files = session_files(&root.join("projects"))?;
        Ok(files
            .into_iter()
            .filter(|file| is_uuid(&file.stem))
            .map(|file| Session {
                id: file.stem.clone(),
                native_id: file.stem,
                project: file.project,
                path: file.path,
                size: file.size,
                modified: file.modified,
            })
            .collect())
    }

    fn content(&self, session: &Session) -> Content {
        Content::File(session.path.clone())
    }
}

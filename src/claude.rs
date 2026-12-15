//! Claude Code as a client of Gage: adding the Gage server to it, so
//! that Claude can query the user's sessions.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

/// The name Claude Code knows the Gage server by.
const SERVER_NAME: &str = "gage";

/// The file names the `claude` program can have. On Windows, npm also
/// installs a shell script named `claude`, which Windows cannot run.
#[cfg(windows)]
const PROGRAM_NAMES: &[&str] = &["claude.exe", "claude.cmd"];
#[cfg(not(windows))]
const PROGRAM_NAMES: &[&str] = &["claude"];

/// The `claude` program, or `None` when Claude Code is not installed.
pub fn find_claude() -> Option<PathBuf> {
    find_in(&env::var_os("PATH")?)
}

/// The first `claude` program in the directories `path_var` lists.
fn find_in(path_var: &OsStr) -> Option<PathBuf> {
    env::split_paths(path_var)
        .flat_map(|dir| PROGRAM_NAMES.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Add the server at `mcp_url` to Claude Code for this user, in place
/// of a server added before.
pub fn add_server(claude: &Path, mcp_url: &str) -> anyhow::Result<()> {
    // `claude mcp add` refuses a name that is taken. The removal fails
    // when no server was added before, which is the state the add needs.
    Command::new(claude)
        .args(REMOVE_ARGS)
        .output()
        .context("running claude mcp remove")?;
    let output = Command::new(claude)
        .args(add_args(mcp_url))
        .output()
        .context("running claude mcp add")?;
    if !output.status.success() {
        bail!(
            "claude mcp add failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

const REMOVE_ARGS: [&str; 5] = ["mcp", "remove", "--scope", "user", SERVER_NAME];

/// The server is added at user scope, so every project of this user
/// has it.
fn add_args(mcp_url: &str) -> [&str; 8] {
    [
        "mcp",
        "add",
        "--scope",
        "user",
        "--transport",
        "http",
        SERVER_NAME,
        mcp_url,
    ]
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn claude_is_found_under_each_program_name() {
        for name in PROGRAM_NAMES {
            let empty = tempfile::tempdir().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join(name);
            fs::write(&program, "").unwrap();
            let path_var = env::join_paths([empty.path(), dir.path()]).unwrap();
            assert_eq!(find_in(&path_var), Some(program));
        }
    }

    #[test]
    fn the_server_is_added_for_the_user_over_http() {
        let args = add_args("http://localhost:3000/mcp").join(" ");
        assert_eq!(
            args,
            "mcp add --scope user --transport http gage http://localhost:3000/mcp"
        );
    }
}

//! Claude Code as a client of Gage: adding the Gage server to it, so
//! that Claude can query the user's sessions.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

/// The name Claude Code knows the Gage server by.
const SERVER_NAME: &str = "gage";

/// The `claude` program, or `None` when Claude Code is not installed.
pub fn find_claude() -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    env::split_paths(&path_var)
        .map(|dir| dir.join("claude"))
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
    use super::*;

    #[test]
    fn the_server_is_added_for_the_user_over_http() {
        let args = add_args("http://localhost:3000/mcp").join(" ");
        assert_eq!(
            args,
            "mcp add --scope user --transport http gage http://localhost:3000/mcp"
        );
    }
}

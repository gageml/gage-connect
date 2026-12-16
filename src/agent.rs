//! The coding agents as clients of Gage: adding the Gage server to them, so
//! that they can search the user's sessions.

use std::env;
use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, bail};
use serde_json::{Value, json};

use crate::credential;

/// The name an agent knows the Gage server by, which is part of the name
/// of each tool: `mcp__gage_connect__query`.
const SERVER_NAME: &str = "gage_connect";

/// A coding agent that the Gage server can be added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    OpenCode,
    Pi,
}

impl Agent {
    const ALL: [Self; 3] = [Self::Claude, Self::OpenCode, Self::Pi];

    /// The name of its source, which is also that of its program.
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }

    /// What the user calls it.
    pub fn label(self) -> &'static str {
        label(self.name())
    }

    fn is_installed(self) -> bool {
        env::var_os("PATH").is_some_and(|path_var| {
            env::split_paths(&path_var).any(|dir| dir.join(self.name()).is_file())
        })
    }

    /// Add the Gage server at `server` for this user, so that every project
    /// has it, in place of one added before.
    fn add_server(self, server: &str) -> anyhow::Result<()> {
        let connect = env::current_exe().context("finding this program")?;
        let args = match self {
            Self::Claude => {
                // `claude mcp add-json` may refuse a name that is taken. The
                // removal fails when no server was added before, which is
                // the state the add needs.
                self.run(&["mcp", "remove", "--scope", "user", SERVER_NAME].map(str::to_string))?;
                let config = server_config(&connect, server)?.to_string();
                ["mcp", "add-json", "--scope", "user", SERVER_NAME, &config]
                    .map(str::to_string)
                    .to_vec()
            }
            Self::OpenCode => {
                opencode_args(&credential::authorization_path(&credential::path()), server)
            }
            Self::Pi => pi_args(&connect, server)?,
        };
        self.checked(&args)
    }

    fn checked(self, args: &[String]) -> anyhow::Result<()> {
        let output = self.run(args)?;
        if !output.status.success() {
            bail!(
                "{} mcp failed: {}",
                self.name(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    fn run(self, args: &[String]) -> anyhow::Result<Output> {
        Command::new(self.name())
            .args(args)
            .output()
            .with_context(|| format!("running {}", self.name()))
    }
}

/// Add the Gage server at `server` to every agent that is installed, and
/// say for each how that went.
pub fn add_to_all(server: &str) -> Vec<(Agent, anyhow::Result<()>)> {
    Agent::ALL
        .into_iter()
        .filter(|agent| agent.is_installed())
        .map(|agent| (agent, agent.add_server(server)))
        .collect()
}

/// Whether Claude Code is among those the server was `added` to.
pub fn has_claude(added: &[(Agent, anyhow::Result<()>)]) -> bool {
    added
        .iter()
        .any(|(agent, result)| *agent == Agent::Claude && result.is_ok())
}

/// What the user calls the agent that a source is named for.
pub fn label(name: &str) -> &str {
    match name {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "pi" => "Pi",
        name => name,
    }
}

/// The arguments that add the server to OpenCode, which puts the content of
/// the file at `authorization` in the header when it starts.
fn opencode_args(authorization: &Path, server: &str) -> Vec<String> {
    let header = format!("Authorization={{file:{}}}", authorization.display());
    let url = format!("{server}/mcp");
    [
        "mcp",
        "add",
        SERVER_NAME,
        "--url",
        &url,
        "--header",
        &header,
    ]
    .map(str::to_string)
    .to_vec()
}

/// The arguments that add the server to Pi. Pi runs the command after `!`
/// for the value of the header, so its config never holds the secret.
fn pi_args(connect: &Path, server: &str) -> anyhow::Result<Vec<String>> {
    let header = format!(
        "Authorization=!{}",
        connect_command(connect, server, "authorization")?
    );
    let url = format!("{server}/mcp");
    Ok([
        "mcp",
        "add",
        SERVER_NAME,
        "--url",
        &url,
        "--header",
        &header,
        "--exposure",
        "direct",
    ]
    .map(str::to_string)
    .to_vec())
}

/// The shell command that runs `mcp <command>` of this program.
fn connect_command(connect: &Path, server: &str, command: &str) -> anyhow::Result<String> {
    let connect = connect
        .to_str()
        .with_context(|| format!("{} is not UTF-8", connect.display()))?;
    Ok(format!(
        "{} --server {} mcp {command}",
        shell_quote(connect),
        shell_quote(server)
    ))
}

/// What Claude Code keeps about the server. It names the command that gives
/// the secret and never holds the secret itself.
fn server_config(program: &Path, server: &str) -> anyhow::Result<Value> {
    Ok(json!({
        "type": "http",
        "url": format!("{server}/mcp"),
        "headersHelper": connect_command(program, server, "headers")?,
    }))
}

/// `text` as one word of a shell command.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_is_given_a_command_and_no_secret() {
        let config = server_config(Path::new("/opt/my apps/it's"), "http://h:1").unwrap();
        assert_eq!(
            config,
            json!({
                "type": "http",
                "url": "http://h:1/mcp",
                "headersHelper": r"'/opt/my apps/it'\''s' --server 'http://h:1' mcp headers",
            })
        );
    }

    #[test]
    fn opencode_is_given_a_file_and_no_secret() {
        let args = opencode_args(Path::new("/h/authorization"), "http://h:1");
        assert_eq!(
            args.join(" "),
            "mcp add gage_connect --url http://h:1/mcp --header \
             Authorization={file:/h/authorization}"
        );
    }

    #[test]
    fn pi_is_given_a_command_and_no_secret() {
        let args = pi_args(Path::new("/opt/gage-connect"), "http://h:1").unwrap();
        assert_eq!(
            args.join(" "),
            "mcp add gage_connect --url http://h:1/mcp --header \
             Authorization=!'/opt/gage-connect' --server 'http://h:1' mcp authorization \
             --exposure direct"
        );
    }
}

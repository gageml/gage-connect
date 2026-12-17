//! The coding agents as clients of Gage: adding the Gage server to them, so
//! that they can search the user's sessions.

use std::env;
use std::path::{self, Path};
use std::process::{Command, Output};

use anyhow::{Context, bail};
use gage_connect::connection::gage_home;
use serde_json::{Value, json};
use toml_edit::{Item, Table, value};

use crate::collect::{Collector, codex::Codex};
use crate::config;
use crate::credential;
use crate::program;

/// The name an agent knows the Gage server by, which is part of the name
/// of each tool: `mcp__gage_connect__query`.
const SERVER_NAME: &str = "gage_connect";

/// A coding agent that the Gage server can be added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
    Pi,
}

impl Agent {
    const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::OpenCode, Self::Pi];

    /// The name of its source, which is also that of its program.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }

    /// What the user calls it.
    pub fn label(self) -> &'static str {
        label(self.name())
    }

    fn is_installed(self) -> bool {
        program::find(self.name()).is_some()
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
            Self::Codex => return self.add_to_codex(&connect, server),
            Self::OpenCode => {
                opencode_args(&credential::authorization_path(&credential::path()), server)
            }
            Self::Pi => pi_args(&connect, server)?,
        };
        self.checked(&args)
    }

    /// Add the server to the config of Codex, whose `mcp add` has no option
    /// for a command that gives headers.
    fn add_to_codex(self, connect: &Path, server: &str) -> anyhow::Result<()> {
        let output = self.run(&["--version".to_string()])?;
        let version = String::from_utf8_lossy(&output.stdout);
        if !can_run_headers_command(&version) {
            bail!(
                "version 0.{CODEX_MINOR} or later is needed, and this is {}",
                version.trim()
            );
        }
        let home = Codex.default_root().context("finding the Codex home")?;
        // Codex runs the command with few of its own variables.
        let gage_home = match env::var_os("GAGE_HOME") {
            Some(_) => Some(path::absolute(gage_home()).context("finding the Gage home")?),
            None => None,
        };
        let headers = codex_headers_command(connect, server, gage_home.as_deref())?;
        add_to_codex_config(&home.join("config.toml"), server, &headers)
    }

    /// Remove the Gage server. One that was not added is as good as removed,
    /// which the commands of the agents call a failure.
    fn remove_server(self) -> anyhow::Result<Removed> {
        match self {
            Self::Claude => {
                self.run(&["mcp", "remove", "--scope", "user", SERVER_NAME].map(str::to_string))?;
            }
            Self::Codex => {
                let home = Codex.default_root().context("finding the Codex home")?;
                let path = home.join("config.toml");
                if path.exists() {
                    remove_from_codex_config(&path)?;
                }
            }
            Self::OpenCode => {
                return Ok(Removed::ByHand(
                    "remove gage_connect from the mcp section of its config",
                ));
            }
            Self::Pi => {
                self.run(&["mcp", "remove", SERVER_NAME].map(str::to_string))?;
            }
        }
        Ok(Removed::Done)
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
        // On Windows a script is run only by its whole name.
        let program = program::find(self.name()).unwrap_or_else(|| self.name().into());
        Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("running {}", self.name()))
    }
}

/// Whether the agent that a source is named for is installed.
pub fn is_installed(name: &str) -> bool {
    let mut agents = Agent::ALL.into_iter();
    agents.any(|agent| agent.name() == name && agent.is_installed())
}

/// Add the Gage server at `server` to every agent that is installed, and
/// say for each how that went.
pub fn add_to_all(server: &str) -> Vec<(Agent, anyhow::Result<()>)> {
    add_to(server, |_| true)
}

/// As `add_to_all`, for the agents that `is_chosen` says.
pub fn add_to(server: &str, is_chosen: impl Fn(Agent) -> bool) -> Vec<(Agent, anyhow::Result<()>)> {
    Agent::ALL
        .into_iter()
        .filter(|agent| agent.is_installed() && is_chosen(*agent))
        .map(|agent| (agent, agent.add_server(server)))
        .collect()
}

/// What came of removing the server from an agent.
pub enum Removed {
    Done,
    /// The agent has no command for it, and this is what the user can do.
    ByHand(&'static str),
}

/// Remove the Gage server from every agent that is installed.
pub fn remove_from_all() -> Vec<(Agent, anyhow::Result<Removed>)> {
    Agent::ALL
        .into_iter()
        .filter(|agent| agent.is_installed())
        .map(|agent| (agent, agent.remove_server()))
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

/// The first minor version of Codex 0 that can run a command for headers.
/// Earlier ones ignore the setting, and would be refused by the server.
const CODEX_MINOR: u32 = 148;

/// Whether the Codex that says `version`, such as `codex-cli 0.178.0`, can
/// run a command for headers.
fn can_run_headers_command(version: &str) -> bool {
    let number = version.split_whitespace().last().unwrap_or_default();
    let mut parts = number.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(0), Some(minor)) => minor >= CODEX_MINOR,
        (Some(_), _) => true,
        (None, _) => false,
    }
}

fn codex_headers_command(
    connect: &Path,
    server: &str,
    gage_home: Option<&Path>,
) -> anyhow::Result<String> {
    let Some(home) = gage_home else {
        return connect_command(connect, server, "headers");
    };
    let home = home
        .to_str()
        .with_context(|| format!("{} is not UTF-8", home.display()))?;
    if cfg!(windows) {
        // The shell of Windows cannot set a variable for one command.
        let command = format!("--gage-home {} mcp headers", shell_quote(home));
        return connect_with(connect, server, &command);
    }
    let command = connect_command(connect, server, "headers")?;
    Ok(format!("GAGE_HOME={} {command}", shell_quote(home)))
}

/// Put the server in the Codex config at `path`. What else the user or
/// Codex has set for it is kept, such as which tools need no approval.
fn add_to_codex_config(path: &Path, server: &str, headers: &str) -> anyhow::Result<()> {
    config::edit(path, |document| {
        let mut servers = Table::new();
        servers.set_implicit(true);
        let entry = document
            .entry("mcp_servers")
            .or_insert(Item::Table(servers))
            .as_table_like_mut()
            .context("mcp_servers is not a section")?
            .entry(SERVER_NAME)
            .or_insert(Item::Table(Table::new()))
            .as_table_like_mut()
            .with_context(|| format!("mcp_servers.{SERVER_NAME} is not a section"))?;
        entry.insert("url", value(format!("{server}/mcp")));
        entry.insert("http_headers_helper", value(headers));
        Ok(())
    })
}

fn remove_from_codex_config(path: &Path) -> anyhow::Result<()> {
    config::edit(path, |document| {
        if let Some(servers) = document
            .get_mut("mcp_servers")
            .and_then(Item::as_table_like_mut)
        {
            servers.remove(SERVER_NAME);
        }
        Ok(())
    })
}

/// The arguments that add the server to OpenCode, which puts the content of
/// the file at `authorization` in the header when it starts.
fn opencode_args(authorization: &Path, server: &str) -> Vec<String> {
    let mut path = authorization.display().to_string();
    if cfg!(windows) {
        // It goes into JSON, where a backslash would stand for something else.
        path = path.replace('\\', "/");
    }
    let header = format!("Authorization={{file:{path}}}");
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
    connect_with(connect, server, &format!("mcp {command}"))
}

fn connect_with(connect: &Path, server: &str, arguments: &str) -> anyhow::Result<String> {
    let connect = connect
        .to_str()
        .with_context(|| format!("{} is not UTF-8", connect.display()))?;
    Ok(format!(
        "{} --server {} {arguments}",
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
#[cfg(windows)]
fn shell_quote(text: &str) -> String {
    // The shell is cmd.exe for one agent and bash for another. Both take
    // this, and Windows takes either slash. A path cannot have a quotation
    // mark.
    format!("\"{}\"", text.replace('\\', "/"))
}

/// `text` as one word of a shell command.
#[cfg(unix)]
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_command_is_one_that_both_shells_run() {
        let (connect, home) = (Path::new(r"C:\a b\gage-connect.exe"), Path::new(r"D:\g"));
        assert_eq!(
            connect_command(connect, "http://h:1", "headers").unwrap(),
            r#""C:/a b/gage-connect.exe" --server "http://h:1" mcp headers"#
        );
        assert_eq!(
            codex_headers_command(connect, "http://h:1", Some(home)).unwrap(),
            r#""C:/a b/gage-connect.exe" --server "http://h:1" --gage-home "D:/g" mcp headers"#
        );
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn codex_is_given_a_command_and_keeps_its_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codex/config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();
        let add = |server: &str| {
            let home = Some(Path::new("/my gage"));
            let headers = codex_headers_command(Path::new("/opt/connect"), server, home).unwrap();
            add_to_codex_config(&path, server, &headers).unwrap();
        };
        let entry = |server: &str| {
            format!(
                "[mcp_servers.gage_connect]\nurl = \"{server}/mcp\"\nhttp_headers_helper = \
                 \"GAGE_HOME='/my gage' '/opt/connect' --server '{server}' mcp headers\"\n"
            )
        };
        add("http://h:1");
        assert_eq!(read(), entry("http://h:1"));

        let before = "# mine\nmodel = \"m\" # fast\n\n[mcp_servers.other]\ncommand = \"x\"\n\n";
        let after = "\n[mcp_servers.gage_connect.tools.query]\napproval_mode = \"approve\"\n";
        std::fs::write(&path, format!("{before}{}{after}", entry("http://h:1"))).unwrap();
        add("http://h:2");
        assert_eq!(read(), format!("{before}{}{after}", entry("http://h:2")));
    }

    #[test]
    fn a_codex_that_cannot_run_the_command_is_known_by_its_version() {
        for version in [
            "codex-cli 0.148.0\n",
            "codex-cli 0.178.0-alpha.1",
            "codex-cli 1.0.0",
        ] {
            assert!(can_run_headers_command(version), "{version}");
        }
        for version in ["codex-cli 0.147.9", "codex-cli", ""] {
            assert!(!can_run_headers_command(version), "{version}");
        }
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

    #[cfg(unix)]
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

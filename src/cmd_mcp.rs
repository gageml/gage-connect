//! The `mcp` commands: giving the coding agents the server's MCP endpoint.

use anyhow::{Context, anyhow};
use clap::Subcommand;
use gage_connect::connection::{self, Connection};
use serde_json::{Value, json};

use crate::agent;
use crate::client::Client;
use crate::cmd_auth;
use crate::error::CliError;

#[derive(Subcommand)]
pub enum McpCommand {
    /// Add the server to Claude Code, Codex, OpenCode, and Pi
    ///
    /// Adds it to those that are installed, for every project, and replaces
    /// an earlier one. A later login needs no new add.
    Add,

    /// Print the request headers that prove the login, as JSON
    ///
    /// Claude Code and Codex run this. The output holds the secret of this computer.
    Headers,

    /// Print the value of the Authorization header that proves the login
    ///
    /// Pi runs this. The output holds the secret of this computer.
    Authorization,
}

pub fn run(command: &McpCommand, client: &Client) -> Result<(), CliError> {
    match command {
        McpCommand::Add => add(client),
        McpCommand::Headers => headers(client),
        McpCommand::Authorization => authorization(client),
    }
}

fn add(client: &Client) -> Result<(), CliError> {
    let added = agent::add_to_all(client.server());
    if added.is_empty() {
        return Err(anyhow!("no coding agent was found").into());
    }
    let mut has_failed = false;
    for (agent, result) in &added {
        match result {
            Ok(()) => println!("Added {} to {}", client.server(), agent.label()),
            Err(e) => {
                has_failed = true;
                eprintln!("Not added to {}: {e:#}", agent.label());
            }
        }
    }
    let path = connection::path();
    // With no login there is no record yet, and `auth login` makes one.
    if let Some(connection) = Connection::load(&path).context("reading the connection record")? {
        Connection {
            claude_code: agent::has_claude(&added),
            ..connection
        }
        .save(&path)
        .context("recording the connection")?;
    }
    if let Err(e) = cmd_auth::credential(client) {
        println!("They will connect once you log in: {e:#}");
    }
    if has_failed {
        return Err(CliError::exit(1));
    }
    Ok(())
}

fn headers(client: &Client) -> Result<(), CliError> {
    let credential = cmd_auth::credential(client)?;
    println!("{}", header_json(&credential.secret));
    Ok(())
}

fn authorization(client: &Client) -> Result<(), CliError> {
    println!("{}", bearer(&cmd_auth::credential(client)?.secret));
    Ok(())
}

fn header_json(secret: &str) -> Value {
    json!({ "Authorization": bearer(secret) })
}

fn bearer(secret: &str) -> String {
    format!("Bearer {secret}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headers_are_strings_by_name() {
        assert_eq!(
            header_json("s").to_string(),
            r#"{"Authorization":"Bearer s"}"#
        );
    }
}

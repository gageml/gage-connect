//! The `status` command: what this computer's connection to Gage is.

use anyhow::Context;

use crate::error::CliError;
use gage_connect::connection::{self, Connection};

pub fn run() -> Result<(), CliError> {
    let connection =
        Connection::load(&connection::path()).context("reading the connection record")?;
    for line in status_lines(connection.as_ref()) {
        println!("{line}");
    }
    Ok(())
}

fn status_lines(connection: Option<&Connection>) -> Vec<String> {
    let Some(connection) = connection else {
        return vec!["Not connected. Run gage-connect init to connect.".to_string()];
    };
    let mut lines = vec![match &connection.server {
        Some(server) => format!("Connected as {} to {server}", connection.login),
        None => format!("Connected as {}", connection.login),
    }];
    lines.push(
        if connection.claude_code {
            "Gage is added to Claude Code"
        } else {
            "Gage is not added to Claude Code"
        }
        .to_string(),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_the_user_the_server_and_claude_code() {
        let connection = Connection {
            login: "octocat".to_string(),
            server: Some("http://localhost:3000".to_string()),
            claude_code: true,
        };
        assert_eq!(
            status_lines(Some(&connection)),
            [
                "Connected as octocat to http://localhost:3000",
                "Gage is added to Claude Code"
            ]
        );
    }

    #[test]
    fn status_without_a_connection_says_how_to_connect() {
        let lines = status_lines(None);
        assert_eq!(lines.len(), 1);
        assert!(lines.concat().contains("gage-connect init"));
    }
}

//! The `status` command: what this computer's connection to Gage is.

use anyhow::Context;

use crate::error::CliError;
use gage_connect::connection::{self, Connection};

pub fn run() -> Result<(), CliError> {
    let connection =
        Connection::load(&connection::path()).context("reading the connection record")?;
    println!("{}", status_line(connection.as_ref()));
    Ok(())
}

fn status_line(connection: Option<&Connection>) -> String {
    match connection {
        Some(connection) => format!("Connected as {}", connection.login),
        None => "Not connected. Run gage-connect init to connect.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_the_connected_user() {
        let connection = Connection {
            login: "octocat".to_string(),
        };
        assert_eq!(status_line(Some(&connection)), "Connected as octocat");
    }

    #[test]
    fn status_without_a_connection_says_how_to_connect() {
        assert!(status_line(None).contains("gage-connect init"));
    }
}

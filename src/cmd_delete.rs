//! The `delete` command: removing the user's data from the server.

use std::io::{self, BufRead, Write};

use anyhow::Context;

use crate::client::Client;
use crate::cmd_auth;
use crate::error::CliError;

const AGREEMENT: &str = "I AGREE";

pub fn run(client: &Client) -> Result<(), CliError> {
    let credential = cmd_auth::credential(client)?;
    println!("This will delete your data on the server. Type \"{AGREEMENT}\" and press Enter");
    print!("> ");
    io::stdout().flush().context("asking for agreement")?;
    if !agreed(io::stdin().lock()).context("reading the answer")? {
        println!("Nothing was deleted");
        return Err(CliError::exit(1));
    }
    let sessions = client.delete_data(&credential.secret)?;
    println!("Deleted {sessions} sessions from {}", client.server());
    Ok(())
}

/// Whether the next line of `input` is the agreement, as it is written.
fn agreed(mut input: impl BufRead) -> io::Result<bool> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim() == AGREEMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_words_agree() {
        assert!(agreed("I AGREE\n".as_bytes()).unwrap());
        for answer in ["", "\n", "y\n", "yes\n", "i agree\n", "I AGREE not\n"] {
            assert!(!agreed(answer.as_bytes()).unwrap(), "{answer:?}");
        }
    }
}

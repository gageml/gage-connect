//! The `delete` command: removing the user's data from the server.

use std::io::{self, BufRead, Write};

use anyhow::Context;
use gage_connect::state::Control;

use crate::client::Client;
use crate::cmd_auth;
use crate::error::CliError;

const AGREEMENT: &str = "I AGREE";

pub fn run(client: &Client, yes: bool) -> Result<(), CliError> {
    let credential = cmd_auth::credential(client)?;
    if !yes && !ask()? {
        println!("Nothing was deleted");
        return Err(CliError::exit(1));
    }
    // Paused first, so that nothing is sent again after the deletion. Other
    // computers learn of it from the server.
    let earlier = Control::load().context("reading what is set")?;
    Control::deleted().save().context("pausing")?;
    let sessions = match client.delete_data(&credential.secret) {
        Ok(sessions) => sessions,
        Err(e) => {
            earlier.save().context("resuming")?;
            return Err(e.into());
        }
    };
    println!("Deleted {sessions} sessions from {}", client.server());
    println!("Copying is paused. To copy sessions again, run: gage-connect resume");
    Ok(())
}

fn ask() -> anyhow::Result<bool> {
    println!("This will delete your data on the server. Type \"{AGREEMENT}\" and press Enter");
    print!("> ");
    io::stdout().flush().context("asking for agreement")?;
    agreed(io::stdin().lock()).context("reading the answer")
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

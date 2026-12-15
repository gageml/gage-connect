//! The `query` command: SQL over the sessions on the server, from the
//! command line or from a prompt.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::time::Instant;

use anyhow::Context;
use clap::Args;
use gage_connect::connection;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

use crate::client::Client;
use crate::cmd_auth;
use crate::error::CliError;
use crate::wire::{Format, Query};

#[derive(Args)]
pub struct QueryArgs {
    /// SQL to run, one statement in each argument
    sql: Vec<String>,

    /// Output format: table, csv, json, ndjson, or yaml
    #[arg(short, long, default_value = "table")]
    format: Format,

    /// Show how long each query takes
    #[arg(long)]
    timing: bool,
}

pub fn run(client: &Client, args: &QueryArgs) -> Result<(), CliError> {
    let credential = cmd_auth::credential(client)?;
    let mut session = Session {
        client,
        secret: &credential.secret,
        format: args.format,
        timing: args.timing,
    };
    if args.sql.is_empty() {
        repl(&mut session)?;
    } else {
        for sql in &args.sql {
            session.run(sql.trim().trim_end_matches(';'))?;
        }
    }
    Ok(())
}

/// Where queries go and how their results are shown.
struct Session<'a> {
    client: &'a Client,
    secret: &'a str,
    format: Format,
    timing: bool,
}

impl Session<'_> {
    fn run(&self, sql: &str) -> anyhow::Result<()> {
        let start = Instant::now();
        let query = Query {
            sql: sql.to_string(),
            format: self.format,
        };
        let answer = self.client.query(self.secret, &query)?;
        let elapsed = start.elapsed();
        match write!(io::stdout(), "{}", answer.text) {
            // The reader, such as `head`, has had enough
            Err(e) if e.kind() == ErrorKind::BrokenPipe => return Ok(()),
            result => result.context("writing the result")?,
        }
        if answer.rows == 0 && self.format == Format::Table {
            println!("No rows");
        }
        if let Some(note) = &answer.note {
            eprintln!("{note}");
        }
        if self.timing {
            let word = if answer.rows == 1 { "row" } else { "rows" };
            let ms = elapsed.as_secs_f64() * 1000.0;
            println!("Time: {ms:.0} ms ({} {word})", answer.rows);
        }
        Ok(())
    }
}

fn repl(session: &mut Session) -> anyhow::Result<()> {
    let history = connection::gage_home()
        .join("connect")
        .join("query_history");
    let mut editor = DefaultEditor::new().context("starting the prompt")?;
    if history.exists() {
        editor
            .load_history(&history)
            .with_context(|| format!("reading {}", history.display()))?;
    }
    println!("Type SQL followed by ; or \\? for help");
    let mut sql = String::new();
    loop {
        let prompt = if sql.is_empty() { "gage> " } else { "   -> " };
        let line = match editor.readline(prompt) {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => {
                sql.clear();
                continue;
            }
            Err(ReadlineError::Eof) => break,
            Err(e) => return Err(e).context("reading a line"),
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if sql.is_empty() && line.starts_with('\\') {
            editor.add_history_entry(line)?;
            match Command::parse(line) {
                Ok(Command::Quit) => break,
                Ok(command) => command.run(session),
                Err(message) => eprintln!("{message}"),
            }
            continue;
        }
        if !sql.is_empty() {
            sql.push('\n');
        }
        sql.push_str(line);
        if sql.ends_with(';') {
            editor.add_history_entry(&sql)?;
            show_error(session.run(sql.trim_end_matches(';')));
            sql.clear();
        }
    }
    if let Some(dir) = history.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    editor
        .save_history(&history)
        .with_context(|| format!("writing {}", history.display()))
}

fn show_error(result: anyhow::Result<()>) {
    if let Err(e) = result {
        eprintln!("Error: {e:#}");
    }
}

/// A line that starts with a backslash.
#[derive(Debug, PartialEq)]
enum Command {
    Tables,
    Describe(String),
    Format(Format),
    Timing(Option<bool>),
    Help,
    Quit,
}

impl Command {
    /// The command in `line`. The error is the message for the user.
    fn parse(line: &str) -> Result<Self, String> {
        let (name, arg) = match line.split_once(char::is_whitespace) {
            Some((name, arg)) => (name, Some(arg.trim())),
            None => (line, None),
        };
        match (name, arg) {
            ("\\d", None) => Ok(Self::Tables),
            ("\\d", Some(table)) => Ok(Self::Describe(table.trim_end_matches(';').to_string())),
            ("\\format", Some(format)) => format.parse().map(Self::Format),
            ("\\format", None) => Err("Usage: \\format <table|csv|json|ndjson|yaml>".to_string()),
            ("\\timing", None) => Ok(Self::Timing(None)),
            ("\\timing", Some("on")) => Ok(Self::Timing(Some(true))),
            ("\\timing", Some("off")) => Ok(Self::Timing(Some(false))),
            ("\\timing", Some(_)) => Err("Usage: \\timing [on|off]".to_string()),
            ("\\?" | "\\help", _) => Ok(Self::Help),
            ("\\q", _) => Ok(Self::Quit),
            _ => Err(format!("Unknown command: {name}. Type \\? for help")),
        }
    }

    fn run(self, session: &mut Session) {
        match self {
            Self::Tables => show_error(session.run(TABLES)),
            Self::Describe(table) => {
                let table = table.replace('\'', "''");
                show_error(session.run(&format!(
                    "SELECT name, type FROM pragma_table_info('{table}')"
                )));
            }
            Self::Format(format) => session.format = format,
            Self::Timing(timing) => {
                session.timing = timing.unwrap_or(!session.timing);
                println!("Timing is {}", if session.timing { "on" } else { "off" });
            }
            Self::Help => println!("{HELP}"),
            Self::Quit => {}
        }
    }
}

/// The names that start with an underscore are the server's own.
const TABLES: &str = "SELECT name FROM sqlite_schema WHERE type IN ('table', 'view') \
                      AND substr(name, 1, 1) <> '_' ORDER BY name";

const HELP: &str = "\
\\d                List tables
\\d <table>        Show the columns of a table
\\format <format>  Set the output format: table, csv, json, ndjson, or yaml
\\timing [on|off]  Show how long each query takes
\\q                Quit
\\?                Show this help";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backslash_commands_are_read() {
        let parse = |line| Command::parse(line);
        assert_eq!(parse("\\d"), Ok(Command::Tables));
        assert_eq!(
            parse("\\d  session;"),
            Ok(Command::Describe("session".to_string()))
        );
        assert_eq!(parse("\\format yaml"), Ok(Command::Format(Format::Yaml)));
        assert_eq!(parse("\\timing off"), Ok(Command::Timing(Some(false))));
        assert_eq!(parse("\\q"), Ok(Command::Quit));
        for line in ["\\x", "\\format", "\\format xml", "\\timing maybe"] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}

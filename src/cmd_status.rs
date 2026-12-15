//! The `status` command: who the user is, what this site is called, and
//! where its sessions are, or with `--stored` what the server has.

use std::collections::BTreeMap;

use anyhow::{Context, anyhow};
use gage_connect::connection::{self, Connection};

use crate::client::{Client, not_logged_in};
use crate::cmd_auth;
use crate::cmd_sessions::{self, human_size, sessions_of};
use crate::collect;
use crate::config::{self, Config};
use crate::error::CliError;
use crate::wire::Held;

pub fn run(client: &Client) -> Result<(), CliError> {
    let config = Config::load(&config::path())?;
    let site = config.site()?;
    let connection =
        Connection::load(&connection::path()).context("reading the connection record")?;
    // What is known locally is shown even when the server is down.
    let user = match cmd_auth::logged_in_as(client) {
        Ok(Some(login)) => login,
        Ok(None) => "not logged in".to_string(),
        Err(e) => format!("unknown: {e:#}"),
    };
    println!("Server  {}", client.server());
    println!("User    {user}");
    println!("Site    {site}");
    println!("Claude  {}", claude_code(connection.as_ref()));
    println!();
    println!("Sources");
    let (sources, unknown) = collect::known(&config);
    let width = sources.iter().map(|s| s.name.len()).max().unwrap_or(0);
    for source in sources {
        let sessions = sessions_of(&source)?;
        let size = sessions.iter().map(|s| s.size).sum();
        println!(
            "  {:width$}  {:>6} sessions  {:>8}  {}",
            source.name,
            sessions.len(),
            human_size(size),
            source.root.display(),
        );
    }
    for source in unknown {
        println!("  {source}: not supported");
    }
    Ok(())
}

/// Whether this program added Gage to Claude Code.
fn claude_code(connection: Option<&Connection>) -> &'static str {
    if connection.is_some_and(|c| c.claude_code) {
        "Gage is added to Claude Code"
    } else {
        "not added. Run: gage-connect mcp add"
    }
}

pub fn run_stored(client: &Client) -> Result<(), CliError> {
    let server = client.server();
    let Some(login) = cmd_auth::logged_in_as(client)? else {
        return Err(anyhow!(not_logged_in(server)).into());
    };
    let held = cmd_sessions::held(client)?;
    println!("Server  {server}");
    println!("User    {login}");
    if held.is_empty() {
        println!();
        println!("No sessions");
    }
    for (site, types) in totals(&held) {
        println!();
        println!("{site}");
        let width = types.keys().map(|t| t.len()).max().unwrap_or(0);
        for (session_type, total) in types {
            let partial = match total.partial {
                0 => String::new(),
                n => format!("  ({n} not complete)"),
            };
            println!(
                "  {session_type:width$}  {:>6} sessions  {:>8}{partial}",
                total.sessions,
                human_size(total.size),
            );
        }
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
struct Total {
    sessions: usize,
    /// The content the server has, in bytes.
    size: u64,
    /// Sessions whose content has not all arrived.
    partial: usize,
}

/// What the server has, by site and then by session type.
fn totals(held: &[Held]) -> BTreeMap<&str, BTreeMap<&str, Total>> {
    let mut sites: BTreeMap<&str, BTreeMap<&str, Total>> = BTreeMap::new();
    for session in held {
        let types = sites.entry(&session.attrs.site).or_default();
        let total = types.entry(&session.attrs.session_type).or_default();
        total.sessions += 1;
        total.size += session.size;
        total.partial += usize::from(!session.is_whole());
    }
    sites
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Attrs;

    #[test]
    fn totals_are_kept_by_site_and_type() {
        let held = |site: &str, session_type: &str, size| Held {
            id: "x".to_string(),
            size,
            attrs: Attrs {
                session_type: session_type.to_string(),
                content_format: "claude-jsonl 1".to_string(),
                site: site.to_string(),
                source: "claude:/x".to_string(),
                native_id: "x".to_string(),
                project: "p".to_string(),
                native_mtime: 1,
                native_size: 10,
                cursor: None,
            },
        };
        let held = [
            held("zuni", "pi", 10),
            held("zuni", "claude", 10),
            held("chi01", "claude", 10),
            held("zuni", "claude", 4),
        ];
        let total = |sessions, size, partial| Total {
            sessions,
            size,
            partial,
        };
        assert_eq!(
            totals(&held),
            BTreeMap::from([
                ("chi01", BTreeMap::from([("claude", total(1, 10, 0))])),
                (
                    "zuni",
                    BTreeMap::from([("claude", total(2, 14, 1)), ("pi", total(1, 10, 0))])
                ),
            ])
        );
    }
}

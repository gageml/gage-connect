//! The `list` and `push` commands, and choosing sessions.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufWriter, ErrorKind, Write};
use std::slice;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow, bail};
use chrono::{DateTime, Local};
use clap::Args;
use gage_connect::state::Control;

use crate::client::Client;
use crate::cmd_auth;
use crate::cmd_run;
use crate::collect::{self, Session, Source};
use crate::config::{self, Config};
use crate::error::CliError;
use crate::push::{self, Pushed, Sent, Site};
use crate::wire::Held;

pub fn list(source: &str) -> Result<(), CliError> {
    let sources = sources_named(
        &Config::load(&config::path())?,
        slice::from_ref(&source.to_string()),
    )?;
    let mut sessions = Vec::new();
    for source in &sources {
        sessions.extend(sessions_of(source)?);
    }
    write_lines(sessions.iter().map(|session| {
        let modified = session.modified.into();
        format!(
            "{}  {}  {:>8}  {}",
            session.id,
            local_time(modified),
            human_size(session.size),
            session.project,
        )
    }))
}

/// List the sessions the server has, of one type when `session_type` is
/// given, latest modified first.
pub fn list_stored(client: &Client, session_type: Option<&str>) -> Result<(), CliError> {
    let mut held = held(client)?;
    if let Some(wanted) = session_type {
        let types: BTreeSet<String> = held.iter().map(|h| h.attrs.session_type.clone()).collect();
        held.retain(|h| h.attrs.session_type == wanted);
        if held.is_empty() {
            let types: Vec<_> = types.into_iter().collect();
            return Err(anyhow!(
                "the server has no {wanted} sessions. It has: {}",
                if types.is_empty() {
                    "none".to_string()
                } else {
                    types.join(", ")
                }
            )
            .into());
        }
    }
    held.sort_by_key(|h| Reverse(h.attrs.native_mtime));
    let widest = |text: fn(&Held) -> &str| held.iter().map(|h| text(h).len()).max().unwrap_or(0);
    let type_width = widest(|h| &h.attrs.session_type);
    let site_width = widest(|h| &h.attrs.site);
    write_lines(held.iter().map(|h| {
        let modified = DateTime::from_timestamp_millis(h.attrs.native_mtime).unwrap_or_default();
        format!(
            "{}  {}  {:>8}  {:type_width$}  {:site_width$}  {}{}",
            h.id,
            local_time(modified.into()),
            human_size(h.size),
            h.attrs.session_type,
            h.attrs.site,
            h.attrs.project,
            if h.is_whole() { "" } else { "  (not complete)" },
        )
    }))
}

/// The sessions the server has for the logged-in user.
pub fn held(client: &Client) -> anyhow::Result<Vec<Held>> {
    let credential = cmd_auth::credential(client)?;
    let site = Config::load(&config::path())?.site()?;
    Ok(Site::new(client, &credential.secret, &site, None).held()?)
}

fn local_time(time: DateTime<Local>) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn write_lines(mut lines: impl Iterator<Item = String>) -> Result<(), CliError> {
    let mut out = BufWriter::new(io::stdout().lock());
    let result = lines
        .try_for_each(|line| writeln!(out, "{line}"))
        .and_then(|()| out.flush());
    match result {
        // The reader, such as `head`, has had enough
        Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
        result => result.context("writing the list")?,
    }
    Ok(())
}

#[derive(Args)]
pub struct PushArgs {
    /// Source of the sessions, as named by status (default is those chosen
    /// in setup)
    source: Option<String>,

    /// Sessions to send, by id or the start of one (default is all)
    sessions: Vec<String>,

    /// Send sessions modified within the last N days
    #[arg(short, long, value_name = "N", conflicts_with = "sessions")]
    days: Option<u32>,

    /// Send at most the N latest sessions
    #[arg(short = 'n', long, value_name = "N", conflicts_with = "sessions")]
    limit: Option<usize>,
}

/// Push the sessions that `args` names or selects, the latest modified
/// first. A session that fails does not stop the others.
pub fn push(client: &Client, args: &PushArgs) -> Result<(), CliError> {
    let config = Config::load(&config::path())?;
    let sources = sources_named(&config, args.source.as_slice())?;
    let mut found = Vec::new();
    for source in &sources {
        let sessions = sessions_of(source)?;
        found.extend(
            sessions
                .into_iter()
                .map(|session| Found { source, session }),
        );
    }
    let chosen = if args.sessions.is_empty() {
        // A choice for this command is in place of the one in setup.
        if let Some(since) = config.connect.since
            && args.days.is_none()
            && args.limit.is_none()
        {
            let since = SystemTime::from(since);
            found.retain(|found| found.session.modified >= since);
        }
        select(found, SystemTime::now(), args.days, args.limit)
    } else {
        named(found, &args.sessions)?
    };
    let credential = cmd_auth::credential(client)?;
    let site_name = config.site()?;
    let control = Control::load().context("reading whether data was deleted")?;
    if control.is_deleted {
        return Err(anyhow!(push::DELETED).into());
    }
    let site = Site::new(client, &credential.secret, &site_name, control.deletion);
    let mut held: HashMap<_, _> = site
        .held()
        .map_err(anyhow::Error::from)?
        .into_iter()
        .map(|h| ((h.attrs.session_type.clone(), h.id.clone()), h))
        .collect();
    cmd_run::keep_deletion(site.deletion())?;
    let (mut sent, mut relabeled, mut current, mut failed) = (0, 0, 0, 0);
    for Found { source, session } in chosen {
        let session_type = source.collector.session_type().to_string();
        let mut held = held.remove(&(session_type, session.id.clone()));
        match site.push(source, &session, &mut held) {
            Ok(Pushed::Current | Pushed::Waiting(Sent { bytes: 0, .. })) => current += 1,
            Ok(Pushed::Relabeled) => relabeled += 1,
            Ok(Pushed::Sent(content) | Pushed::Waiting(content)) => {
                sent += 1;
                println!("{}  {}  sent {content}", source.name, session.id);
            }
            Err(push::Error::Session(e)) => {
                failed += 1;
                eprintln!("{}  {}  failed: {e:#}", source.name, session.id);
            }
            Err(e) => {
                return Err(anyhow!(e).context(format!("pushing {}", session.id)).into());
            }
        }
    }
    if relabeled > 0 {
        println!("{relabeled} moved to site {site_name}");
    }
    println!("{sent} sent, {current} already current");
    if failed > 0 {
        return Err(anyhow!("{failed} failed").into());
    }
    Ok(())
}

/// A session and the source it was found at.
#[derive(Debug)]
pub struct Found<'a> {
    pub source: &'a Source,
    pub session: Session,
}

/// Those of `found` that were modified in the `days` before `now`, the
/// latest modified first, and no more than `limit`.
pub fn select(
    mut found: Vec<Found>,
    now: SystemTime,
    days: Option<u32>,
    limit: Option<usize>,
) -> Vec<Found> {
    if let Some(since) = days.and_then(|days| now.checked_sub(DAY * days)) {
        found.retain(|f| f.session.modified >= since);
    }
    found.sort_by_key(|f| Reverse(f.session.modified));
    found.truncate(limit.unwrap_or(usize::MAX));
    found
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The sources the user calls `names`. When there are none, those chosen
/// in setup, or all when none were.
pub fn sources_named(config: &Config, names: &[String]) -> anyhow::Result<Vec<Source>> {
    let (mut sources, _) = collect::known(config);
    let names = match &config.connect.sources {
        Some(chosen) if names.is_empty() => chosen,
        _ => names,
    };
    if let Some(name) = names.iter().find(|n| sources.iter().all(|s| s.name != **n)) {
        let known: Vec<_> = sources.iter().map(|s| s.name.as_str()).collect();
        bail!("there is no source {name:?}. Sources: {}", known.join(", "));
    }
    sources.retain(|s| names.is_empty() || names.contains(&s.name));
    Ok(sources)
}

/// The sessions at `source`, the latest modified first.
pub fn sessions_of(source: &Source) -> anyhow::Result<Vec<Session>> {
    source
        .sessions()
        .with_context(|| format!("looking for sessions in {}", source.root.display()))
}

/// The one session for each of `prefixes` whose id starts with it.
fn named<'a>(mut found: Vec<Found<'a>>, prefixes: &[String]) -> anyhow::Result<Vec<Found<'a>>> {
    let mut chosen = Vec::new();
    for prefix in prefixes {
        let is_match = |f: &Found| f.session.id.starts_with(prefix.as_str());
        // Named before, by the same or a longer prefix
        if chosen.iter().any(is_match) && !found.iter().any(is_match) {
            continue;
        }
        let mut matches = (0..found.len()).filter(|i| found.get(*i).is_some_and(is_match));
        match (matches.next(), matches.next()) {
            (Some(i), None) => chosen.push(found.remove(i)),
            (None, _) => bail!("there is no session {prefix:?}"),
            (Some(_), Some(_)) => bail!("more than one session starts with {prefix:?}"),
        }
    }
    Ok(chosen)
}

/// A size in the largest decimal unit that gives at least 1.
pub fn human_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "kB", "MB"] {
        if value < 1000.0 {
            let digits = usize::from(unit != "B");
            return format!("{value:.digits$} {unit}");
        }
        value /= 1000.0;
    }
    format!("{value:.1} GB")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn source() -> Source {
        collect::known(&Config::default()).0.remove(0)
    }

    fn found<'a>(source: &'a Source, id: &str, modified: SystemTime) -> Found<'a> {
        Found {
            source,
            session: Session {
                id: id.to_string(),
                native_id: id.to_string(),
                project: "p".to_string(),
                path: PathBuf::new(),
                size: 1,
                modified,
            },
        }
    }

    fn ids(found: &[Found]) -> Vec<String> {
        found.iter().map(|f| f.session.id.clone()).collect()
    }

    #[test]
    fn a_selection_is_by_days_and_then_by_number() {
        let (now, source) = (SystemTime::now(), source());
        let select = |days, limit| {
            let found = [7, 0, 30, 2]
                .into_iter()
                .map(|days| found(&source, &days.to_string(), now - DAY * days))
                .collect();
            ids(&select(found, now, days, limit))
        };
        assert_eq!(select(None, None), ["0", "2", "7", "30"]);
        assert_eq!(select(Some(7), None), ["0", "2", "7"]);
        assert_eq!(select(Some(1), None), ["0"]);
        assert_eq!(select(None, Some(2)), ["0", "2"]);
        assert_eq!(select(Some(7), Some(1)), ["0"]);
        // Further back than the clock goes is every session
        assert_eq!(select(Some(u32::MAX), None), ["0", "2", "7", "30"]);
    }

    #[test]
    fn a_session_is_named_by_a_start_that_only_it_has() {
        let source = source();
        let named = |prefixes: &[&str]| {
            let found = ["abc", "abd", "x"]
                .map(|id| found(&source, id, SystemTime::now()))
                .into();
            let prefixes: Vec<_> = prefixes.iter().map(|p| p.to_string()).collect();
            named(found, &prefixes).map(|found| ids(&found))
        };
        assert_eq!(named(&["x", "abc"]).unwrap(), ["x", "abc"]);
        assert_eq!(named(&["x", "x"]).unwrap(), ["x"]);
        assert!(named(&["ab"]).is_err());
        assert!(named(&["y"]).is_err());
    }

    #[test]
    fn a_source_that_is_not_known_is_refused() {
        let names = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|n| n.to_string()).collect();
            sources_named(&Config::default(), &names)
                .map(|sources| sources.into_iter().map(|s| s.name).collect::<Vec<_>>())
        };
        assert_eq!(names(&[]).unwrap(), ["claude", "codex", "opencode", "pi"]);
        assert_eq!(names(&["pi"]).unwrap(), ["pi"]);
        assert!(names(&["pi", "other"]).is_err());

        let mut config = Config::default();
        config.connect.sources = Some(vec!["pi".to_string()]);
        let chosen = |names: &[String]| sources_named(&config, names).unwrap().remove(0).name;
        assert_eq!(chosen(&[]), "pi");
        assert_eq!(chosen(&["claude".to_string()]), "claude");
    }

    #[test]
    fn sizes_use_the_largest_unit_that_fits() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(337_000), "337.0 kB");
        assert_eq!(human_size(1_764_112_737), "1.8 GB");
    }
}

//! Copying sessions in the terminal during setup, with something to read
//! while that goes on.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, anyhow};
use console::{Term, measure_text_width, style};
use indicatif::{ProgressBar, ProgressStyle};

use crate::client::Client;
use crate::cmd_auth;
use crate::cmd_run;
use crate::cmd_sessions::{Found, select, sources_named};
use crate::config::Config;
use crate::dialog;
use crate::push::{Error, Site};
use crate::style::{PROGRESS_CHARS, SPINNER_FRAMES};

/// What the user can ask an agent as it is, with no edit.
pub const PROMPTS: [&str; 3] = [
    "Use Gage to find what I left unfinished in this project.",
    "Use Gage to find the main design decisions in this project over the last two weeks. \
     For each one, say why we made it and what we rejected.",
    "Use Gage to compare this project's design docs with my recent sessions. \
     List what is out of date.",
];

/// How long each prompt is shown while sessions are copied.
const PROMPT_TIME: Duration = Duration::from_secs(8);

#[derive(Debug, Default, PartialEq)]
pub struct Copied {
    /// The sessions that the server has as they are here.
    pub sessions: usize,
    pub failed: usize,
    /// Those left out because of the limit.
    pub left: usize,
    /// Why the first that failed did.
    pub reason: Option<String>,
}

/// Copy the sessions the config chooses, the latest first, and no more than
/// `limit`. Ctrl-C ends it with `None`.
pub fn run(
    client: &Client,
    config: &Config,
    limit: Option<usize>,
) -> anyhow::Result<Option<Copied>> {
    let sources = sources_named(config, &[])?;
    let credential = cmd_auth::credential(client)?;
    let site_name = config.site()?;
    let mut found = Vec::new();
    for source in &sources {
        let sessions = source
            .sessions()
            .with_context(|| format!("looking for sessions in {}", source.root.display()))?;
        found.extend(
            sessions
                .into_iter()
                .map(|session| Found { source, session }),
        );
    }
    if let Some(since) = config.connect.since {
        let since = SystemTime::from(since);
        found.retain(|found| found.session.modified >= since);
    }
    let all = found.len();
    let chosen = select(found, SystemTime::now(), None, limit);
    let mut copied = Copied {
        left: all - chosen.len(),
        ..Copied::default()
    };

    let site = Site::new(client, &credential.secret, &site_name, None);
    let mut held: HashMap<_, _> = site
        .held()?
        .into_iter()
        .map(|h| ((h.attrs.session_type.clone(), h.id.clone()), h))
        .collect();
    cmd_run::keep_deletion(site.deletion())?;
    let display = Display::start(chosen.len());
    for Found { source, session } in chosen {
        if dialog::interrupted() {
            return Ok(None);
        }
        let key = (
            source.collector.session_type().to_string(),
            session.id.clone(),
        );
        match site.push(source, &session, &mut held.remove(&key)) {
            Ok(_) => copied.sessions += 1,
            Err(Error::Session(e)) => {
                copied.failed += 1;
                copied
                    .reason
                    .get_or_insert_with(|| format!("{}: {e:#}", session.id));
            }
            Err(e) => return Err(anyhow!(e).context("copying sessions")),
        }
        display.bar.inc(1);
    }
    Ok(Some(copied))
}

/// The progress and a prompt below it, within the line that the dialog
/// draws. It is removed when this is dropped.
struct Display {
    bar: ProgressBar,
    is_over: std::sync::Arc<AtomicBool>,
}

impl Display {
    fn start(total: usize) -> Self {
        let gutter = style("│").cyan().to_string();
        let template = format!(
            "{gutter}\n{gutter}  {{spinner}} Copying sessions  \
             {{bar:30.white/bright.black}}  {{pos}} of {{len}}\n{{msg}}"
        );
        let bar_style = ProgressStyle::with_template(&template)
            .expect("the template should be valid")
            .progress_chars(PROGRESS_CHARS)
            .tick_strings(&SPINNER_FRAMES);
        let bar = ProgressBar::new(total as u64).with_style(bar_style);
        bar.enable_steady_tick(Duration::from_millis(100));
        let is_over = std::sync::Arc::new(AtomicBool::new(false));
        let (shown, over) = (bar.clone(), std::sync::Arc::clone(&is_over));
        thread::spawn(move || {
            for prompt in PROMPTS.iter().cycle() {
                let lines = prompt_box(&[prompt], box_width());
                let text: String = lines
                    .iter()
                    .map(|line| format!("\n{gutter}  {line}"))
                    .collect();
                shown.set_message(format!(
                    "{gutter}\n{gutter}  {}{text}\n{gutter}",
                    style("You can ask your agent:").dim()
                ));
                let until = Instant::now() + PROMPT_TIME;
                while Instant::now() < until {
                    if over.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        Self { bar, is_over }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        self.bar.finish_and_clear();
    }
}

/// The width of a box, within the line that the dialog draws.
pub fn box_width() -> usize {
    let width = usize::from(Term::stderr().size().1);
    width.saturating_sub(4).clamp(30, 72)
}

/// `prompts` as they look when typed in a terminal, in a border that is
/// `width` wide.
pub fn prompt_box(prompts: &[&str], width: usize) -> Vec<String> {
    let inner = width - 4;
    let border = |left: char, right: char| {
        style(format!("{left}{}{right}", "─".repeat(width - 2)))
            .dim()
            .to_string()
    };
    let mut lines = vec![border('╭', '╮')];
    for (i, prompt) in prompts.iter().enumerate() {
        if i > 0 {
            lines.push(row("", inner));
        }
        for (n, line) in textwrap::wrap(prompt, inner - 2).iter().enumerate() {
            let mark = if n == 0 {
                style(">").cyan().to_string()
            } else {
                " ".to_string()
            };
            lines.push(row(&format!("{mark} {line}"), inner));
        }
    }
    lines.push(border('╰', '╯'));
    lines
}

fn row(text: &str, inner: usize) -> String {
    let side = style("│").dim();
    let space = " ".repeat(inner.saturating_sub(measure_text_width(text)));
    format!("{side} {text}{space} {side}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_a_box_is_as_wide() {
        for width in [30, 72] {
            let lines = prompt_box(&PROMPTS, width);
            for line in &lines {
                assert_eq!(measure_text_width(line), width, "{line}");
            }
            let marks = lines.iter().filter(|line| line.contains('>')).count();
            assert_eq!(marks, PROMPTS.len());
        }
    }
}

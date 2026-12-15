//! What the user sees while sessions are copied.
//!
//! On a terminal this is an area that is drawn in place, so that how to
//! stop stays in sight however many sessions there are. Otherwise it is
//! lines with the time, since the output may be kept as a log.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Local;
use console::{Term, style, truncate_str};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

use crate::agent;
use crate::style::{PROGRESS_CHARS, SPINNER_FRAMES};

const HEADING: &str = "Copying sessions (press Ctrl-C at any time to stop)";

const STOPPED: &str = "Gage is stopped.\n\
                       To resume copying sessions run 'gage-connect run'";

/// The last lines of the area while there are sessions to copy.
const PROGRESS: &str = "{msg}\n{spinner} {bar:30.white/bright.black} {pos} of {len} sessions";

const WAITING: &str = "Waiting for new sessions";

const UP_TO_DATE: &str = "All sessions are up to date";

#[derive(Clone)]
pub struct Screen(Arc<Mutex<State>>);

struct State {
    /// The area, or `None` when the output is not a terminal.
    area: Option<ProgressBar>,
    /// The ids of the sessions that were copied, by the name of their
    /// source.
    copied: BTreeMap<String, HashSet<String>>,
    /// Whether every session was looked at once.
    is_caught_up: bool,
}

impl Screen {
    pub fn new() -> Self {
        let area = io::stdout().is_terminal().then(|| {
            ProgressBar::with_draw_target(None, ProgressDrawTarget::stdout())
                .with_style(area_style("{msg}\n{spinner} {prefix}"))
        });
        Self(Arc::new(Mutex::new(State {
            area,
            copied: BTreeMap::new(),
            is_caught_up: false,
        })))
    }

    pub fn start(&self) {
        let state = self.state();
        match &state.area {
            Some(area) => {
                area.set_prefix("Looking for sessions");
                state.draw();
                area.enable_steady_tick(Duration::from_millis(100));
            }
            None => println!("{HEADING}"),
        }
    }

    /// Say that a session was copied. Only a log has the `line` about it,
    /// since a session's id and size mean little to the user.
    pub fn copied(&self, source: &str, id: &str, line: &str) {
        let mut state = self.state();
        let ids = state.copied.entry(source.to_string()).or_default();
        ids.insert(id.to_string());
        if state.area.is_none() {
            print_with_time(line);
        }
    }

    /// Say something that stays in sight, such as a failure.
    pub fn note(&self, line: &str) {
        match &self.state().area {
            Some(area) => area.println(line),
            None => print_with_time(line),
        }
    }

    /// Say how many of all sessions the server has, until it has them all
    /// for the first time.
    pub fn progress(&self, done: usize, total: usize) {
        let state = self.state();
        if let Some(area) = &state.area
            && !state.is_caught_up
        {
            if area.length().is_none() {
                area.set_style(area_style(PROGRESS));
            }
            area.set_length(total as u64);
            area.set_position(done as u64);
        }
    }

    /// Say that every session was looked at, the first time this is called.
    pub fn caught_up(&self) {
        let mut state = self.state();
        if state.is_caught_up {
            return;
        }
        state.is_caught_up = true;
        match &state.area {
            Some(area) => {
                // Nothing moves from here on, so nothing is drawn while idle.
                area.disable_steady_tick();
                area.set_style(area_style("{msg}\n{prefix}"));
                area.set_prefix(WAITING);
                state.draw();
            }
            None if state.copied.is_empty() => println!("{UP_TO_DATE}"),
            None => {
                for line in state.summary() {
                    println!("{line}");
                }
            }
        }
    }

    /// Say that the program stops. Nothing can be shown after this, so the
    /// process must end.
    pub fn stop(&self) {
        let state = self.state();
        let mut text = String::new();
        if let Some(area) = &state.area {
            area.disable_steady_tick();
            area.finish_and_clear();
        }
        // A log has these lines from when the first round was complete.
        if state.area.is_some() || !state.is_caught_up {
            for line in state.summary() {
                text.push_str(&line);
                text.push('\n');
            }
        }
        // The terminal may be gone, and then nobody reads this.
        let written = write!(io::stdout(), "\n{text}{STOPPED}\n");
        drop(written);
        // What else is being shown waits for this lock until the end.
        std::mem::forget(state);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    #[cfg(test)]
    pub fn summary(&self) -> Vec<String> {
        self.state().summary()
    }
}

impl State {
    fn summary(&self) -> Vec<String> {
        self.copied
            .iter()
            .map(|(source, ids)| {
                let noun = if ids.len() == 1 {
                    "session"
                } else {
                    "sessions"
                };
                format!("Copied {} {} {noun}", ids.len(), agent::label(source))
            })
            .collect()
    }

    fn draw(&self) {
        let Some(area) = &self.area else { return };
        // A line that wraps would make the area taller than it is meant
        // to be.
        let width = usize::from(Term::stdout().size().1).saturating_sub(1);
        let text = style(truncate_str(HEADING, width, "…")).bold().to_string();
        area.set_message(text);
        // A change soon after another is not drawn otherwise, and there is
        // none after the last session is copied.
        area.force_draw();
    }
}

fn area_style(template: &str) -> ProgressStyle {
    let frames: Vec<&str> = SPINNER_FRAMES.iter().copied().chain([" "]).collect();
    ProgressStyle::with_template(template)
        .expect("the template should be valid")
        .tick_strings(&frames)
        .progress_chars(PROGRESS_CHARS)
}

fn print_with_time(line: &str) {
    println!("{}  {line}", Local::now().format("%Y-%m-%d %H:%M:%S"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_session_is_counted_once_for_its_agent() {
        let screen = Screen::new();
        for id in ["1", "2", "2"] {
            screen.copied("claude", id, "line");
        }
        screen.copied("pi", "1", "line");
        assert_eq!(
            screen.summary(),
            ["Copied 2 Claude Code sessions", "Copied 1 Pi session"]
        );
    }
}

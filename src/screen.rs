//! What the user sees while sessions are copied.
//!
//! On a terminal this is an area that is drawn in place, so that how to
//! stop stays in sight however many sessions there are. Otherwise it is
//! lines with the time, since the output may be kept as a log.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use console::{Term, style, truncate_str};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

use crate::agent;
use crate::style::{PROGRESS_CHARS, SPINNER_FRAMES};

const HEADING: &str = "Copying sessions (press Ctrl-C to stop)";

const STOPPED: &str = "Gage is stopped.\n\
                       To resume copying sessions run 'gage-connect run'";

// The message of the area is the heading and the notices. How the copying
// stands is the last line.

const LOOKING: &str = "{msg}\n{spinner} Looking for sessions";

const PROGRESS: &str = "{msg}\n{spinner} {bar:30.white/bright.black} {pos} of {len} sessions";

/// The area once every session was looked at, while there are no notices.
const WAITING: &str = "{msg}\nWaiting for sessions";

/// As `WAITING`, while there are notices.
const COPIED: &str = "{msg}";

const UP_TO_DATE: &str = "All sessions are up to date";

/// How long the notice of a copied session is shown.
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// The most notices shown at once. A first run copies many sessions in a
/// short time.
const MAX_NOTICES: usize = 5;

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
    notices: Notices,
    /// Whether a thread is there to remove the notices.
    is_removing: bool,
}

/// What is shown for a short time about the sessions copied last, the
/// oldest first, and when each is to go.
#[derive(Default)]
struct Notices(VecDeque<(String, Instant)>);

impl Notices {
    fn add(&mut self, line: &str, now: Instant) {
        if self.0.len() == MAX_NOTICES {
            self.0.pop_front();
        }
        self.0.push_back((line.to_string(), now + NOTICE_TIME));
    }

    /// Remove those whose time is over. Returns how long the next one has
    /// left, or `None` when there are no more.
    fn expire(&mut self, now: Instant) -> Option<Duration> {
        self.0.retain(|(_, until)| *until > now);
        self.0.front().map(|(_, until)| *until - now)
    }

    /// The line of each, cut to `width`.
    fn lines(&self, width: usize) -> Vec<String> {
        self.0
            .iter()
            .map(|(line, _)| truncate_str(line, width, "…").into_owned())
            .collect()
    }
}

impl Screen {
    pub fn new() -> Self {
        let area = io::stdout().is_terminal().then(|| {
            ProgressBar::with_draw_target(None, ProgressDrawTarget::stdout())
                .with_style(area_style(LOOKING))
        });
        Self(Arc::new(Mutex::new(State {
            area,
            copied: BTreeMap::new(),
            is_caught_up: false,
            notices: Notices::default(),
            is_removing: false,
        })))
    }

    pub fn start(&self) {
        let state = self.state();
        match &state.area {
            Some(area) => {
                // Drawing leaves the cursor at the far right. A terminal
                // that cannot hide it still shows the area.
                drop(Term::stdout().hide_cursor());
                state.draw();
                area.enable_steady_tick(Duration::from_millis(100));
            }
            // Nobody can press a key for a log.
            None => println!("Copying sessions"),
        }
    }

    /// Say that a session was copied. On a terminal the `line` about it is
    /// shown for a short time.
    pub fn copied(&self, source: &str, id: &str, line: &str) {
        let mut state = self.state();
        let ids = state.copied.entry(source.to_string()).or_default();
        ids.insert(id.to_string());
        if state.area.is_none() {
            print_with_time(line);
            return;
        }
        state.notices.add(line, Instant::now());
        state.draw();
        if !state.is_removing {
            state.is_removing = true;
            let screen = self.clone();
            thread::spawn(move || screen.remove_notices());
        }
    }

    /// Remove each notice when its time is over, until there are none.
    fn remove_notices(&self) {
        loop {
            let mut state = self.state();
            let left = state.notices.expire(Instant::now());
            state.draw();
            let Some(left) = left else {
                state.is_removing = false;
                return;
            };
            drop(state);
            thread::sleep(left);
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

    /// Show the cursor again. It must be called before the process ends in
    /// another way than through `stop`.
    pub fn restore_cursor(&self) {
        if self.state().area.is_some() {
            drop(Term::stdout().show_cursor());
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
            drop(Term::stdout().show_cursor());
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
        let heading = style(truncate_str(HEADING, width, "…")).bold();
        let mut text = heading.to_string();
        let notices = self.notices.lines(width);
        if self.is_caught_up {
            let is_waiting = notices.is_empty();
            area.set_style(area_style(if is_waiting { WAITING } else { COPIED }));
        }
        for line in notices {
            text.push_str(&format!("\n{}", style(line).dim()));
        }
        area.set_message(text);
        // A change soon after another is not drawn otherwise, and there is
        // none after the last session is copied.
        area.force_draw();
    }
}

pub fn area_style(template: &str) -> ProgressStyle {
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
    fn a_notice_goes_when_its_time_is_over() {
        let start = Instant::now();
        let second = Duration::from_secs(1);
        let mut notices = Notices::default();
        notices.add("first", start);
        notices.add("second", start + second);
        assert_eq!(notices.expire(start + second), Some(second * 2));
        assert_eq!(notices.lines(80), ["first", "second"]);
        assert_eq!(notices.lines(4), ["fir…", "sec…"]);
        assert_eq!(notices.expire(start + second * 3), Some(second));
        assert_eq!(notices.lines(80), ["second"]);
        assert_eq!(notices.expire(start + second * 4), None);
        assert_eq!(notices.lines(80), [""; 0]);
    }

    #[test]
    fn the_oldest_notice_makes_room_for_a_new_one() {
        let mut notices = Notices::default();
        for n in 0..=MAX_NOTICES {
            notices.add(&n.to_string(), Instant::now());
        }
        assert_eq!(notices.lines(80), ["1", "2", "3", "4", "5"]);
    }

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

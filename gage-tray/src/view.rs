//! What the applet shows, made from what is known of the copying.

use chrono::{DateTime, Local};
use gage_connect::state::{Activity, Phase};

#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub status: String,
    pub account: String,
    /// Whether there is a login to log out of.
    pub is_logged_in: bool,
    /// What the item that opens the user's page is called.
    pub open: String,
    /// The command in the place for pausing, and what it is called.
    pub main: (&'static str, Command),
    pub history: String,
    /// The choices that go further back than now.
    pub further: Vec<(&'static str, &'static str)>,
    /// Each agent with its name, label, and whether it is copied from.
    pub agents: Vec<(String, String, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Pause,
    Resume,
    Start,
    LogIn,
}

/// The choices of history: the name, the argument of the command, and how
/// many days it is.
const HISTORY: [(&str, &str, i64); 3] = [
    ("Last 30 days", "30", 30),
    ("Last 3 months", "90", 90),
    ("Last year", "365", 365),
];

const ALL: (&str, &str) = ("Everything", "all");

const DAY: i64 = 24 * 60 * 60;

impl View {
    /// `login` is the user's, when known, `server` is the URL of the server,
    /// and `now` is in UNIX seconds.
    pub fn new(activity: Option<&Activity>, login: Option<&str>, server: &str, now: i64) -> Self {
        let phase = activity.map(|a| &a.phase);
        let main = match phase {
            Some(Phase::Paused | Phase::Deleted) => ("Resume Copying", Command::Resume),
            Some(Phase::SignedOut) => ("Log In…", Command::LogIn),
            None | Some(Phase::Stopped) => ("Start Copying", Command::Start),
            Some(_) => ("Pause Copying", Command::Pause),
        };
        let since = activity.and_then(|a| a.since);
        let further = match since {
            None => Vec::new(),
            Some(since) => HISTORY
                .iter()
                .filter(|(_, _, days)| now - days * DAY < since)
                .map(|(label, argument, _)| (*label, *argument))
                .chain([ALL])
                .collect(),
        };
        let account = match (login, activity) {
            (Some(login), Some(activity)) => format!("{login} on {}", activity.site),
            (Some(login), None) => login.to_string(),
            (None, _) => "Not logged in".to_string(),
        };
        Self {
            status: phase.map_or("Gage is not running".to_string(), status),
            account,
            is_logged_in: login.is_some(),
            open: format!("Open {}", host(server)),
            main,
            history: match since.and_then(|since| DateTime::from_timestamp(since, 0)) {
                Some(since) => {
                    let since = since.with_timezone(&Local).format("%b %-d, %Y");
                    format!("History: Since {since}")
                }
                None => "History: Everything".to_string(),
            },
            further,
            agents: activity
                .iter()
                .flat_map(|a| &a.agents)
                .map(|a| (a.name.clone(), a.label.clone(), a.is_chosen))
                .collect(),
        }
    }

    /// Whether the menu has the same items as that of `other`, with at most
    /// other text.
    pub fn has_items_of(&self, other: &Self) -> bool {
        self.further == other.further
            && self.agents == other.agents
            && self.is_logged_in == other.is_logged_in
    }
}

/// The URL of a server without its scheme.
fn host(server: &str) -> &str {
    let host = server.split_once("://").map_or(server, |(_, host)| host);
    host.trim_end_matches('/')
}

fn status(phase: &Phase) -> String {
    match phase {
        Phase::Starting => "Looking for sessions".to_string(),
        Phase::Copying { done, total } => format!("Copying {done} of {total} sessions"),
        Phase::UpToDate { total, failed: 0 } => format!("Up to date: {}", sessions(*total)),
        Phase::UpToDate { failed, .. } => format!("{} could not be copied", sessions(*failed)),
        Phase::Paused => "Paused".to_string(),
        Phase::Deleted => "Paused: your data was deleted".to_string(),
        Phase::Offline => "Offline. Trying again".to_string(),
        Phase::SignedOut => "You need to log in".to_string(),
        Phase::Stopped => "Gage is not running".to_string(),
        Phase::Failed { reason } => {
            let reason: String = reason.chars().take(80).collect();
            format!("Stopped: {reason}")
        }
    }
}

fn sessions(count: usize) -> String {
    let noun = if count == 1 { "session" } else { "sessions" };
    format!("{count} {noun}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = "https://gage.io";

    fn activity(phase: Phase, since: Option<i64>) -> Activity {
        Activity {
            phase,
            version: "1".to_string(),
            server: "http://x".to_string(),
            site: "ada@box".to_string(),
            agents: Vec::new(),
            since,
        }
    }

    #[test]
    fn only_history_that_goes_further_back_is_a_choice() {
        let now = 1000 * DAY;
        let further = |since| {
            let activity = activity(Phase::Starting, since);
            let view = View::new(Some(&activity), None, SERVER, now);
            view.further.iter().map(|(_, a)| *a).collect::<Vec<_>>()
        };
        assert_eq!(further(None), [""; 0]);
        assert_eq!(further(Some(now - 10 * DAY)), ["30", "90", "365", "all"]);
        assert_eq!(further(Some(now - 100 * DAY)), ["365", "all"]);
        assert_eq!(further(Some(now - 900 * DAY)), ["all"]);
    }

    #[test]
    fn what_the_user_can_do_follows_from_how_it_stands() {
        let main = |phase| {
            View::new(Some(&activity(phase, None)), None, SERVER, 0)
                .main
                .1
        };
        assert_eq!(
            main(Phase::UpToDate {
                total: 1,
                failed: 0
            }),
            Command::Pause
        );
        assert_eq!(main(Phase::Deleted), Command::Resume);
        assert_eq!(main(Phase::SignedOut), Command::LogIn);
        assert_eq!(main(Phase::Stopped), Command::Start);
        assert_eq!(View::new(None, None, SERVER, 0).main.1, Command::Start);
    }

    #[test]
    fn a_login_changes_the_items() {
        let view = |login| View::new(None, login, SERVER, 0);
        assert!(view(Some("ada")).is_logged_in);
        assert!(!view(None).is_logged_in);
        assert!(!view(Some("ada")).has_items_of(&view(None)));
        assert!(view(Some("ada")).has_items_of(&view(Some("bob"))));
    }

    #[test]
    fn the_page_is_called_by_its_server() {
        let open = |server| View::new(None, None, server, 0).open;
        assert_eq!(open(SERVER), "Open gage.io");
        assert_eq!(open("http://localhost:3000/"), "Open localhost:3000");
    }

    #[test]
    fn sessions_that_failed_are_not_called_up_to_date() {
        let status = |failed| status(&Phase::UpToDate { total: 9, failed });
        assert_eq!(status(0), "Up to date: 9 sessions");
        assert_eq!(status(1), "1 session could not be copied");
    }
}

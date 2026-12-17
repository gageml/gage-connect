//! Login through the browser on this computer.
//!
//! The program listens on a local port and opens a page of the Gage server.
//! The user logs in there and approves, and the browser brings a code to the
//! port. The program trades the code for a secret. The user stays logged in
//! to the Gage server in the browser too.
//!
//! A code that others get to see is worth nothing to them. The program makes
//! a verifier, shows only its digest in the browser, and has to send the
//! verifier with the code.

use std::env;
use std::io::{self, Empty};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use cliclack as cli;
use sha2::{Digest, Sha256};
use tiny_http::{Header, Request, Response, Server};

use crate::client::Client;
use crate::dialog::{self, DialogError};
use crate::wire::{LoggedIn, Login};

/// How long the user has to answer in the browser.
const TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// How often the wait looks for Ctrl+C.
const PAUSE_SLICE: Duration = Duration::from_millis(100);

/// Whether a browser that this program opens would show on the screen in
/// front of the user. Over SSH it would open on the other computer, if at
/// all.
pub fn is_available() -> bool {
    has_screen(cfg!(any(target_os = "macos", windows)), |name| {
        env::var_os(name).is_some_and(|value| !value.is_empty())
    })
}

fn has_screen(is_always: bool, is_set: impl Fn(&str) -> bool) -> bool {
    let is_remote = is_set("SSH_CONNECTION") || is_set("SSH_TTY");
    !is_remote && (is_always || is_set("DISPLAY") || is_set("WAYLAND_DISPLAY"))
}

/// Have the user log in and approve in the browser. `None` is a refusal by
/// the server.
pub fn log_in(client: &Client) -> Result<Option<LoggedIn>, DialogError> {
    let pending = PendingLogin::start(client)?;
    let url = pending.url();
    // The address is on a line of its own, so that it can be copied.
    cli::log::step(format!(
        "Log in with your browser. If it does not open, go to:\n{url}"
    ))?;
    if let Err(e) = open(&url) {
        cli::log::warning(format!("The browser cannot be opened: {e}"))?;
    }
    let spinner = cli::spinner();
    spinner.start("Waiting...");
    let result = pending.wait(TIMEOUT);
    spinner.clear();
    result
}

#[cfg(windows)]
use gage_connect::browser::open;

/// Open `url` in the user's browser.
#[cfg(unix)]
fn open(url: &str) -> io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // The browser may start as a child of this. In a process group of its
    // own, it is not stopped by a Ctrl+C in this terminal.
    Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// A login the user has yet to approve.
struct PendingLogin<'a> {
    client: &'a Client,
    listener: Server,
    port: u16,
    verifier: String,
    challenge: String,
}

impl<'a> PendingLogin<'a> {
    fn start(client: &'a Client) -> anyhow::Result<Self> {
        let listener = Server::http("127.0.0.1:0")
            .map_err(|e| anyhow!(e))
            .context("listening for the browser")?;
        let port = listener
            .server_addr()
            .to_ip()
            .context("the browser needs a port")?
            .port();
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).context("making a verifier")?;
        let verifier = hex(&bytes);
        let challenge = hex(&Sha256::digest(verifier.as_bytes()));
        Ok(Self {
            client,
            listener,
            port,
            verifier,
            challenge,
        })
    }

    /// The page where the user approves.
    fn url(&self) -> String {
        let name = gethostname::gethostname();
        format!(
            "{}/connect?port={}&challenge={}&name={}",
            self.client.server(),
            self.port,
            self.challenge,
            url_encode(&name.to_string_lossy())
        )
    }

    /// Wait for the browser to bring the user's answer.
    fn wait(&self, timeout: Duration) -> Result<Option<LoggedIn>, DialogError> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if dialog::interrupted() {
                return Err(DialogError::Canceled);
            }
            let request = self
                .listener
                .recv_timeout(PAUSE_SLICE)
                .context("listening for the browser")?;
            let Some(request) = request else { continue };
            match self.answer(request.url()) {
                // Anything on this computer can send a request here.
                None => respond(request, Response::empty(404)),
                Some(Answer::Canceled) => {
                    let text = "Canceled. You can close this page.";
                    respond(request, Response::from_string(text));
                    return Err(DialogError::Canceled);
                }
                Some(Answer::Approved(code)) => {
                    let result = self.client.login(&Login::Browser {
                        code,
                        verifier: self.verifier.clone(),
                    });
                    if matches!(result, Ok(Some(_))) {
                        respond(request, self.to_done_page()?);
                    } else {
                        let text = "The login failed. Your terminal says why.";
                        respond(request, Response::from_string(text).with_status_code(502));
                    }
                    return Ok(result?);
                }
            }
        }
        Err(DialogError::Failed(TIMED_OUT.to_string()))
    }

    /// What a request for `url` says, or `None` when it is not an answer to
    /// this login.
    fn answer(&self, url: &str) -> Option<Answer> {
        let (path, query) = url.split_once('?')?;
        // The values that matter here have no characters that are encoded.
        let param = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value)
        };
        if path != "/" || param("challenge") != Some(&self.challenge) {
            return None;
        }
        match param("code") {
            Some(code) => Some(Answer::Approved(code.to_string())),
            None => param("error").map(|_| Answer::Canceled),
        }
    }

    fn to_done_page(&self) -> anyhow::Result<Response<Empty>> {
        let url = format!("{}/connect/done", self.client.server());
        let location = Header::from_bytes("Location", url)
            .map_err(|()| anyhow!("{} is not a web address", self.client.server()))?;
        Ok(Response::empty(303).with_header(location))
    }
}

enum Answer {
    Approved(String),
    Canceled,
}

/// Answer the browser. The login does not depend on whether that works.
fn respond<R: io::Read>(request: Request, response: Response<R>) {
    if let Err(e) = request.respond(response) {
        eprintln!("The browser did not take an answer: {e}");
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `text` as a value in the query of a URL.
fn url_encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

const TIMED_OUT: &str = "The login was not approved in time. Run the command again, \
                         with --device-code if the browser cannot reach this computer.";

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use crate::fake_server::{BROWSER_CODE, FakeServer, SECRET};

    /// A browser that does not follow a redirect. Gives the status and the
    /// place the answer leads to.
    fn get(url: &str) -> (u16, Option<String>) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let response = agent.get(url).call().unwrap();
        let location = response.headers().get("location");
        let location = location.map(|value| value.to_str().unwrap().to_string());
        (response.status().as_u16(), location)
    }

    #[test]
    fn an_approval_logs_in_and_the_browser_goes_on_to_the_server() {
        let client = FakeServer::start().client();
        let pending = PendingLogin::start(&client).unwrap();
        let local = format!("http://127.0.0.1:{}/", pending.port);
        let good = format!(
            "{local}?challenge={}&code={BROWSER_CODE}",
            pending.challenge
        );
        let browser = thread::spawn(move || {
            for stray in [
                "favicon.ico",
                "",
                "?code=c0de",
                "?challenge=other&code=c0de",
                "?challenge=other&error=canceled",
            ] {
                assert_eq!(get(&format!("{local}{stray}")).0, 404, "{stray}");
            }
            get(&good)
        });
        let Ok(Some(logged_in)) = pending.wait(Duration::from_secs(30)) else {
            panic!("expected a login");
        };
        assert_eq!(logged_in.secret, SECRET);
        let (status, location) = browser.join().unwrap();
        assert_eq!(status, 303);
        assert_eq!(location, Some(format!("{}/connect/done", client.server())));
    }

    #[test]
    fn a_code_the_server_refuses_does_not_log_in() {
        let client = FakeServer::start().client();
        let pending = PendingLogin::start(&client).unwrap();
        let url = format!(
            "http://127.0.0.1:{}/?challenge={}&code=bad",
            pending.port, pending.challenge
        );
        let browser = thread::spawn(move || get(&url));
        assert!(matches!(pending.wait(Duration::from_secs(30)), Ok(None)));
        assert_eq!(browser.join().unwrap(), (502, None));
    }

    #[test]
    fn the_user_can_cancel_in_the_browser_or_not_answer() {
        let client = FakeServer::start().client();
        let pending = PendingLogin::start(&client).unwrap();
        let late = pending.wait(Duration::ZERO);
        assert!(matches!(late, Err(DialogError::Failed(_))));
        let url = format!(
            "http://127.0.0.1:{}/?challenge={}&error=canceled",
            pending.port, pending.challenge
        );
        let browser = thread::spawn(move || get(&url));
        let canceled = pending.wait(Duration::from_secs(30));
        assert!(matches!(canceled, Err(DialogError::Canceled)));
        assert_eq!(browser.join().unwrap().0, 200);
    }

    #[test]
    fn the_page_is_told_the_digest_and_not_the_verifier() {
        let client = Client::new("https://gage.example/");
        let pending = PendingLogin::start(&client).unwrap();
        let url = pending.url();
        let start = format!("https://gage.example/connect?port={}&", pending.port);
        assert!(url.starts_with(&start), "{url}");
        assert!(url.contains(&pending.challenge));
        assert!(!url.contains(&pending.verifier));
        assert_eq!(url_encode("Ada's box"), "Ada%27s%20box");
    }

    #[test]
    fn a_browser_needs_a_screen_in_front_of_the_user() {
        let with = |is_macos, names: &[&str]| has_screen(is_macos, |name| names.contains(&name));
        assert!(with(false, &["DISPLAY"]));
        assert!(with(false, &["WAYLAND_DISPLAY"]));
        assert!(with(true, &[]));
        assert!(!with(false, &[]));
        assert!(!with(false, &["DISPLAY", "SSH_CONNECTION"]));
        assert!(!with(true, &["SSH_TTY"]));
    }
}

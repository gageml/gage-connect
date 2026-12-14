//! The dialog every interactive command runs in: an intro line, steps
//! and prompts, and one outro line that states the outcome.

use std::fmt::Display;
use std::io::{self, ErrorKind, IsTerminal};
use std::sync::atomic::{AtomicBool, Ordering};

use cliclack as cli;
use console::{Term, style};

use crate::error::CliError;
use crate::style as s;

struct GageTheme;

impl cli::Theme for GageTheme {
    fn default_progress_template(&self) -> String {
        s::PROGRESS_TEMPLATE.to_string()
    }

    fn progress_chars(&self) -> String {
        s::PROGRESS_CHARS.to_string()
    }

    /// indicatif takes the last character as the finished-state glyph
    /// and animates the rest, so a space follows the frames.
    fn spinner_chars(&self) -> String {
        format!("{} ", s::SPINNER_FRAMES.concat())
    }

    fn format_footer_with_message(&self, state: &cli::ThemeState, message: &str) -> String {
        format!(
            "{}\n",
            self.bar_color(state).apply_to(match state {
                cli::ThemeState::Active => format!("└  {message}"),
                cli::ThemeState::Cancel => "│\n└  Canceled".to_string(),
                cli::ThemeState::Submit => "│".to_string(),
                cli::ThemeState::Error(err) => format!("└  {err}"),
            })
        )
    }
}

pub enum DialogResult {
    Message(String),
}

impl<S: Into<String>> From<S> for DialogResult {
    fn from(s: S) -> Self {
        DialogResult::Message(s.into())
    }
}

/// Dialog-specific error type that distinguishes between user
/// cancellation (said "no"), Ctrl+C interrupts, and other errors.
pub enum DialogError {
    /// User explicitly declined a prompt (e.g. answered "no" to confirm).
    Canceled,
    /// Ctrl+C pressed during an interactive prompt. Cliclack already
    /// renders its own cancel UI so no outro is needed.
    Interrupted,
    /// The operation failed for a reason the dialog states in one
    /// line. The message goes straight to the outro line.
    Failed(String),
    /// Any other error. Carries `anyhow::Error` so the full source
    /// chain (and any `.context(...)` added at the call site) survives
    /// to the renderer, which prints with `{:#}`.
    Other(anyhow::Error),
}

impl From<io::Error> for DialogError {
    fn from(e: io::Error) -> Self {
        if e.kind() == ErrorKind::Interrupted {
            DialogError::Interrupted
        } else {
            DialogError::Other(e.into())
        }
    }
}

pub fn install_theme() {
    cli::set_theme(GageTheme);
}

pub fn run<F>(title: &str, f: F) -> Result<(), CliError>
where
    F: FnOnce() -> Result<DialogResult, DialogError>,
{
    install_theme();
    let _sigint = SigintGuard::new();
    cli::intro(style(title).bold()).unwrap();
    handle_result(f())
}

/// The dialog prints its own outcome, so a failure exits without a
/// message.
fn handle_result(result: Result<DialogResult, DialogError>) -> Result<(), CliError> {
    match result {
        Ok(DialogResult::Message(msg)) => {
            cli::outro(style(msg).green().bright()).unwrap();
            Ok(())
        }
        Err(DialogError::Interrupted) => {
            // Cliclack already showed cancel UI — nothing more to print
            Ok(())
        }
        Err(DialogError::Canceled) => {
            cli::outro_cancel("Canceled").unwrap();
            Ok(())
        }
        Err(DialogError::Failed(msg)) => {
            cli::outro_cancel(msg).unwrap();
            Err(CliError::exit(1))
        }
        Err(DialogError::Other(e)) => {
            let wrapped = wrap_text(&Term::stderr(), &format!("{e:#}"))
                .lines()
                .map(|l| style(l).red().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            cli::log::error(wrapped).unwrap();
            cli::outro_cancel("Canceled due to errors").unwrap();
            Err(CliError::exit(1))
        }
    }
}

/// RAII guard that routes SIGINT to [`on_sigint`] for its lifetime and
/// restores the previous disposition on drop. The console crate
/// detects Ctrl+C as a 0x03 byte in raw mode and then calls
/// `libc::raise(SIGINT)`; under the default disposition the raised
/// signal terminates the process before the caller can act on the
/// `ErrorKind::Interrupted` returned by the prompt.
struct SigintGuard {
    prev: libc::sighandler_t,
}

impl SigintGuard {
    fn new() -> Self {
        INTERRUPTED.store(false, Ordering::Relaxed);
        let handler = on_sigint as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: on_sigint only touches an atomic and async-signal-safe calls
        let prev = unsafe { libc::signal(libc::SIGINT, handler) };
        Self { prev }
    }
}

impl Drop for SigintGuard {
    fn drop(&mut self) {
        // SAFETY: prev is the disposition signal returned in new
        unsafe {
            libc::signal(libc::SIGINT, self.prev);
        }
    }
}

/// Set by the first Ctrl+C a dialog receives.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The dialog's SIGINT handler. The first Ctrl+C records the request
/// and returns, so a prompt can surface `ErrorKind::Interrupted`. A
/// second Ctrl+C restores the default disposition and re-raises,
/// which terminates the process.
extern "C" fn on_sigint(_: libc::c_int) {
    if INTERRUPTED.swap(true, Ordering::Relaxed) {
        // SAFETY: signal and raise are async-signal-safe
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::raise(libc::SIGINT);
        }
    }
}

/// The confirmation before a write, with the question given; `yes`
/// skips it. `initial` is the answer selected when the prompt opens.
/// Declining cancels the dialog.
pub fn confirm_prompt(yes: bool, prompt: &str, initial: bool) -> Result<(), DialogError> {
    if !ask(yes, prompt, initial)? {
        return Err(DialogError::Canceled);
    }
    Ok(())
}

/// A question whose answer selects a path: declining continues the
/// dialog without the step asked about. `yes` answers it without a
/// prompt.
pub fn ask(yes: bool, prompt: &str, initial: bool) -> Result<bool, DialogError> {
    ask_on(yes, prompt, initial, io::stdin().is_terminal())
}

/// `ask` with the terminal check given: a prompt cannot be answered
/// when stdin is not a terminal, and the failure names the flag that
/// skips it.
fn ask_on(yes: bool, prompt: &str, initial: bool, interactive: bool) -> Result<bool, DialogError> {
    if yes {
        return Ok(true);
    }
    if !interactive {
        return Err(DialogError::Failed(NOT_A_TERMINAL.to_string()));
    }
    Ok(cli::confirm(prompt).initial_value(initial).interact()?)
}

/// The failure of a prompt opened without a terminal.
pub const NOT_A_TERMINAL: &str = "stdin is not a terminal; pass --yes";

/// A step naming a set of objects: `label` on the first line, then
/// one dimmed line per object, so a confirmation that follows refers
/// to a visible list.
pub fn step_list(label: &str, lines: impl IntoIterator<Item = String>) -> io::Result<()> {
    cli::log::step(step_text(
        label,
        lines.into_iter().map(|line| style(line).dim().to_string()),
    ))
}

fn step_text(label: &str, lines: impl IntoIterator<Item = String>) -> String {
    let mut text = label.to_string();
    for line in lines {
        text.push('\n');
        text.push_str(&line);
    }
    text
}

/// A step with one dimmed value line.
pub fn step_value(label: &str, value: impl Display) -> io::Result<()> {
    step_list(label, [value.to_string()])
}

/// Wrap long text for dialog log lines. Width is capped at 79 columns
/// regardless of terminal width, subject to a 40-column floor and the
/// 4-column cliclack gutter. `term` must be the stream the wrapped text
/// is ultimately written to, so the width matches that stream's size.
pub fn wrap_text(term: &Term, text: &str) -> String {
    let width = term.size().1 as usize;
    let width = width.saturating_sub(4).clamp(40, 79);
    textwrap::fill(text, width)
}

#[cfg(test)]
mod tests {
    use console::strip_ansi_codes;

    use super::*;

    #[test]
    fn yes_answers_without_a_terminal() {
        assert!(matches!(ask_on(true, "Continue?", false, false), Ok(true)));
        assert!(matches!(confirm_prompt(true, "Continue?", false), Ok(())));
    }

    #[test]
    fn a_prompt_without_a_terminal_fails_naming_the_flag() {
        match ask_on(false, "Continue?", true, false) {
            Err(DialogError::Failed(msg)) => assert_eq!(msg, NOT_A_TERMINAL),
            _ => panic!("expected the not-a-terminal failure"),
        }
    }

    #[test]
    fn a_step_puts_each_line_under_its_label() {
        let text = step_text("Sources", ["one".to_string(), "two".to_string()]);
        assert_eq!(strip_ansi_codes(&text), "Sources\none\ntwo");
    }
}

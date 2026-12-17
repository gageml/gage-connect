//! The agents of launchd, which macOS runs for a user who is logged in at
//! the screen.
//!
//! `launchctl` is run with the commands that name the user's domain. The
//! earlier ones, such as `load`, end with success also when they fail.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};

use crate::service::State;

/// What an agent runs, and how.
pub struct Spec {
    /// The program and its arguments.
    pub command: Vec<String>,
    pub variables: Vec<(&'static str, String)>,
    /// Whether it is started again when it fails. One that ends as it was
    /// asked to is not.
    pub restarts: bool,
    /// Whether it gives way to what the user does.
    pub is_background: bool,
    /// Where its output goes.
    pub log: Option<PathBuf>,
}

/// An agent, by the name that launchd knows it by.
pub struct Agent(pub &'static str);

impl Agent {
    /// Keep the agent for each login from here on, in place of an earlier
    /// one, and start it.
    pub fn install(&self, spec: &Spec) -> anyhow::Result<()> {
        self.stop()?;
        let path = self.path()?;
        let writing = || format!("writing {}", path.display());
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(writing)?;
        }
        fs::write(&path, plist(self.0, spec)).with_context(writing)?;
        self.start()
    }

    pub fn is_installed(&self) -> bool {
        self.path().is_ok_and(|path| path.exists())
    }

    pub fn state(&self) -> anyhow::Result<State> {
        if !self.is_installed() {
            return Ok(State::NotInstalled);
        }
        let is_running = self.print()?.is_some_and(|text| is_running(&text));
        Ok(if is_running {
            State::Running
        } else {
            State::Stopped
        })
    }

    /// Start the agent, unless it runs.
    pub fn start(&self) -> anyhow::Result<()> {
        if let Some(text) = self.print()? {
            if is_running(&text) {
                return Ok(());
            }
            // launchd has it, and it ended.
            return checked(launchctl(&["kickstart", &self.target()])?);
        }
        let path = self.path()?;
        let path = path
            .to_str()
            .with_context(|| format!("{} is not UTF-8", path.display()))?;
        // launchd refuses one that was disabled, as by `launchctl disable`.
        checked(launchctl(&["enable", &self.target()])?)?;
        checked(launchctl(&["bootstrap", &domain(), path])?)
    }

    /// Stop the agent until the next login.
    pub fn stop(&self) -> anyhow::Result<()> {
        if self.print()?.is_none() {
            return Ok(());
        }
        let output = launchctl(&["bootout", &self.target()])?;
        // It can return before the agent has ended, and with an error that
        // says so. A new one is refused until then.
        for _ in 0..100 {
            if self.print()?.is_none() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        checked(output)?;
        bail!("{} did not end", self.0)
    }

    /// Stop the agent and remove it. Returns whether there was one.
    pub fn uninstall(&self) -> anyhow::Result<bool> {
        self.stop()?;
        let path = self.path()?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }

    fn path(&self) -> anyhow::Result<PathBuf> {
        let home = env::home_dir().context("finding the home directory")?;
        let name = format!("{}.plist", self.0);
        Ok(home.join("Library/LaunchAgents").join(name))
    }

    fn target(&self) -> String {
        format!("{}/{}", domain(), self.0)
    }

    /// What launchd says of the agent, or `None` when it does not have it.
    fn print(&self) -> anyhow::Result<Option<String>> {
        let output = launchctl(&["print", &self.target()])?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
    }
}

/// Whether the user is logged in at the screen, which the agents need. It is
/// not so for one who is there over SSH alone.
pub fn is_available() -> bool {
    launchctl(&["print", &domain()]).is_ok_and(|output| output.status.success())
}

/// The domain of the user's login at the screen.
fn domain() -> String {
    // SAFETY: getuid has no preconditions and cannot fail
    format!("gui/{}", unsafe { libc::getuid() })
}

fn launchctl(args: &[&str]) -> anyhow::Result<Output> {
    Command::new("launchctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("running launchctl")
}

fn checked(output: Output) -> anyhow::Result<()> {
    if !output.status.success() {
        bail!(
            "launchctl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Whether what launchd says of an agent is that it runs, or is about to,
/// as after a failure. Its first line about a state is that of the agent, and
/// what follows is about parts of it.
fn is_running(text: &str) -> bool {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("state = "))
        .is_some_and(|state| state != "not running")
}

fn plist(label: &str, spec: &Spec) -> String {
    let command: String = spec
        .command
        .iter()
        .map(|word| format!("    <string>{}</string>\n", xml(word)))
        .collect();
    let mut rest = String::new();
    if spec.restarts {
        rest += "  <key>KeepAlive</key>\n  <dict>\n    \
                 <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n";
    }
    if spec.is_background {
        rest += "  <key>ProcessType</key>\n  <string>Background</string>\n";
    }
    if let Some(log) = &spec.log {
        let log = xml(&log.to_string_lossy());
        for key in ["StandardOutPath", "StandardErrorPath"] {
            rest += &format!("  <key>{key}</key>\n  <string>{log}</string>\n");
        }
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{command}  </array>
  <key>EnvironmentVariables</key>
  <dict>
{}  </dict>
  <key>RunAtLoad</key>
  <true/>
{rest}</dict>
</plist>
"#,
        variables(&spec.variables)
    )
}

/// The entries of a dictionary of variables in a property list.
pub fn variables(variables: &[(&'static str, String)]) -> String {
    variables
        .iter()
        .map(|(name, value)| {
            let value = xml(value);
            format!("    <key>{name}</key>\n    <string>{value}</string>\n")
        })
        .collect()
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_agent_of_launchd_is_a_property_list() {
        let spec = Spec {
            command: vec!["/Users/a&b/gage-connect".to_string(), "run".to_string()],
            variables: vec![("GAGE_HOME", "/x <y>".to_string())],
            restarts: true,
            is_background: true,
            log: Some(PathBuf::from("/tmp/a&b.log")),
        };
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(plist("io.gage.test", &spec).as_bytes())
            .unwrap();
        let read = |key: &str| {
            let output = Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(file.path())
                .output()
                .unwrap();
            assert!(output.status.success(), "{key}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        };
        assert_eq!(read("ProgramArguments.0"), "/Users/a&b/gage-connect");
        assert_eq!(read("EnvironmentVariables.GAGE_HOME"), "/x <y>");
        assert_eq!(read("KeepAlive.SuccessfulExit"), "false");
        assert_eq!(read("StandardErrorPath"), "/tmp/a&b.log");
    }

    #[test]
    fn the_first_state_is_that_of_the_agent() {
        let text = "gui/501/io.gage.connect = {\n\tstate = running\n\tx = {\n\t\tstate = active\n";
        assert!(is_running(text));
        for state in ["xpcproxy", "spawn scheduled"] {
            assert!(is_running(&format!("\tstate = {state}\n")));
        }
        assert!(!is_running("\tstate = not running\n\tstate = running\n"));
        assert!(!is_running(""));
    }
}

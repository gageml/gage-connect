//! The background service: the `run` command, kept running by the service
//! manager of the operating system for this user alone. That is systemd on
//! Linux and launchd on macOS.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, anyhow};
use service_manager::{
    RestartPolicy, ServiceInstallCtx, ServiceLabel, ServiceLevel, ServiceManager, ServiceStartCtx,
    ServiceStatus, ServiceStatusCtx, ServiceStopCtx, ServiceUninstallCtx,
};

/// launchd knows the service by this name, and systemd by the last two
/// parts of it, as `gage-connect.service`.
const LABEL: &str = "io.gage.connect";

/// What the user can have set to say where things are. The service manager
/// does not run the user's shell, so the service is given what is set now.
const VARIABLES: [&str; 5] = [
    "GAGE_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "PI_CODING_AGENT_DIR",
    "XDG_DATA_HOME",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    NotInstalled,
    Stopped,
    Running,
}

/// Whether this user has a service manager that runs. A container often has
/// none.
pub fn is_available() -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn state() -> anyhow::Result<State> {
    let status = manager()?
        .status(ServiceStatusCtx { label: label()? })
        .context("asking for the state of the service")?;
    Ok(match status {
        ServiceStatus::NotInstalled => State::NotInstalled,
        ServiceStatus::Stopped(_) => State::Stopped,
        ServiceStatus::Running => State::Running,
    })
}

/// Install the service for the program at `program`, in place of an earlier
/// one, and have it run now and from each login on.
pub fn install(program: &Path) -> anyhow::Result<()> {
    let variables = variables();
    let program = program
        .to_str()
        .with_context(|| format!("{} is not UTF-8", program.display()))?;
    let contents = if cfg!(target_os = "macos") {
        plist(program, &variables)
    } else {
        unit(program, &variables)
    };
    let manager = manager()?;
    manager
        .install(ServiceInstallCtx {
            label: label()?,
            program: PathBuf::from(program),
            args: Vec::new(),
            contents: Some(contents),
            username: None,
            working_directory: None,
            environment: None,
            autostart: true,
            restart_policy: RestartPolicy::default(),
        })
        .context("installing the service")?;
    // One that runs is the program as it was before.
    if cfg!(target_os = "linux") && state()? == State::Running {
        stop()?;
    }
    start()
}

/// Those of the variables that are set, with their values.
pub fn variables() -> Vec<(&'static str, String)> {
    VARIABLES
        .iter()
        .filter_map(|name| Some((*name, env::var(name).ok().filter(|v| !v.is_empty())?)))
        .collect()
}

pub fn start() -> anyhow::Result<()> {
    manager()?
        .start(ServiceStartCtx { label: label()? })
        .context("starting the service")
}

/// Stop the service until the next login.
pub fn stop() -> anyhow::Result<()> {
    manager()?
        .stop(ServiceStopCtx { label: label()? })
        .context("stopping the service")
}

/// Stop and remove the service. Returns whether there was one.
pub fn uninstall() -> anyhow::Result<bool> {
    let state = state()?;
    if state == State::NotInstalled {
        return Ok(false);
    }
    if state == State::Running {
        stop()?;
    }
    manager()?
        .uninstall(ServiceUninstallCtx { label: label()? })
        .context("removing the service")?;
    Ok(true)
}

fn manager() -> anyhow::Result<Box<dyn ServiceManager>> {
    let mut manager = <dyn ServiceManager>::native().context("finding the service manager")?;
    manager
        .set_level(ServiceLevel::User)
        .context("asking for a service of this user")?;
    Ok(manager)
}

fn label() -> anyhow::Result<ServiceLabel> {
    LABEL.parse().map_err(|e| anyhow!("{LABEL}: {e}"))
}

/// The systemd unit.
fn unit(program: &str, variables: &[(&str, String)]) -> String {
    let environment: String = variables
        .iter()
        .map(|(name, value)| format!("Environment={}\n", unit_quote(&format!("{name}={value}"))))
        .collect();
    // systemd replaces $NAME in a command, and $$ stands for a dollar sign.
    let program = unit_quote(program).replace('$', "$$");
    format!(
        "[Unit]\n\
         Description=Copy coding agent sessions to Gage\n\
         Documentation=https://gage.io/docs\n\
         \n\
         [Service]\n\
         ExecStart={program} run --service\n\
         {environment}\
         Restart=on-failure\n\
         RestartSec=10\n\
         Nice=10\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

/// `text` as one word of a unit file.
fn unit_quote(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{text}\"")
}

/// The launchd agent. It is not started again when it ends as it was asked
/// to.
fn plist(program: &str, variables: &[(&str, String)]) -> String {
    let variables: String = variables
        .iter()
        .map(|(name, value)| {
            format!(
                "    <key>{name}</key>\n    <string>{}</string>\n",
                xml(value)
            )
        })
        .collect();
    let log = gage_connect::connection::path().with_file_name("connect.log");
    let log = xml(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>run</string>
    <string>--service</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
{variables}  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ProcessType</key>
  <string>Background</string>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
        xml(program)
    )
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_keeps_what_systemd_would_replace() {
        let unit = unit(
            r#"/home/a b/100%$x"\gage-connect"#,
            &[("GAGE_HOME", "/srv/50% off".to_string())],
        );
        let start = r#"ExecStart="/home/a b/100%%$$x\"\\gage-connect" run --service"#;
        assert!(unit.lines().any(|line| line == start), "{unit}");
        let home = r#"Environment="GAGE_HOME=/srv/50%% off""#;
        assert!(unit.lines().any(|line| line == home), "{unit}");
    }

    #[test]
    fn an_agent_of_launchd_is_escaped() {
        let plist = plist("/Users/a&b/gage-connect", &[]);
        assert!(plist.contains("<string>/Users/a&amp;b/gage-connect</string>"));
    }

    #[test]
    fn systemd_knows_the_service_by_the_name_of_the_program() {
        assert_eq!(label().unwrap().to_script_name(), "gage-connect");
    }
}

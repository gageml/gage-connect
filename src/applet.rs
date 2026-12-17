//! The applet in the system tray, which is a program of its own beside this
//! one. The desktop starts it at login.

use std::env;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use gage_connect::state;

use crate::service;

const PROGRAM: &str = "gage-tray";

const ICON: &[u8] = include_bytes!("../assets/gage.png");

/// Whether the applet can be shown: the program is there, and the desktop
/// says that it has a place for it.
pub fn is_available() -> bool {
    let Ok(program) = program() else { return false };
    program.is_file()
        && Command::new(program)
            .arg("--check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}

/// Whether the applet starts at login.
pub fn is_installed() -> bool {
    entries().is_ok_and(|entries| entries.autostart.exists())
}

/// Add the applet to the applications and to what starts at login, and show
/// it now.
pub fn install() -> anyhow::Result<()> {
    let program = program()?;
    let program = program
        .to_str()
        .with_context(|| format!("{} is not UTF-8", program.display()))?;
    let entries = entries()?;
    write(&entries.icon, ICON)?;
    let entry = entry(program, &service::variables());
    write(&entries.application, entry.as_bytes())?;
    write(&entries.autostart, entry.as_bytes())?;
    stop()?;
    start()
}

/// Show the applet, apart from this process and its terminal.
pub fn start() -> anyhow::Result<()> {
    let mut command = Command::new(program()?);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().context("starting the applet")?;
    Ok(())
}

/// End the applet that is shown, if there is one.
pub fn stop() -> anyhow::Result<()> {
    let Some(pid) = state::applet_pid().context("looking for the applet")? else {
        return Ok(());
    };
    // SAFETY: kill has no memory effects. The applet holds the lock that its
    // pid is in, so the pid is its own.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == -1 {
        bail!("ending the applet: {}", io::Error::last_os_error());
    }
    // The next one needs the lock.
    for _ in 0..50 {
        if state::applet_pid()
            .context("looking for the applet")?
            .is_none()
        {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    bail!("the applet did not end")
}

/// End the applet and remove it from the desktop. Returns whether it was
/// there.
pub fn uninstall() -> anyhow::Result<bool> {
    let was_installed = is_installed();
    stop()?;
    let entries = entries()?;
    for path in [entries.icon, entries.application, entries.autostart] {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("removing {}", path.display()));
            }
            _ => {}
        }
    }
    Ok(was_installed)
}

/// The program, which is installed with this one.
pub fn program() -> anyhow::Result<PathBuf> {
    let connect = env::current_exe().context("finding this program")?;
    Ok(connect.with_file_name(PROGRAM))
}

struct Entries {
    icon: PathBuf,
    application: PathBuf,
    autostart: PathBuf,
}

fn entries() -> anyhow::Result<Entries> {
    let home = env::home_dir().context("finding the home directory")?;
    let dir = |var: &str, default: &str| match env::var_os(var) {
        Some(dir) if Path::new(&dir).is_absolute() => PathBuf::from(dir),
        _ => home.join(default),
    };
    let data = dir("XDG_DATA_HOME", ".local/share");
    let config = dir("XDG_CONFIG_HOME", ".config");
    Ok(Entries {
        icon: data.join("icons/hicolor/256x256/apps/gage.png"),
        application: data.join("applications/gage.desktop"),
        autostart: config.join("autostart/gage.desktop"),
    })
}

fn write(path: &Path, content: &[u8]) -> anyhow::Result<()> {
    let writing = || format!("writing {}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(writing)?;
    }
    fs::write(path, content).with_context(writing)
}

/// The desktop entry, which is the same for the applications and for what
/// starts at login. The desktop may not know the variables that the user's
/// shell sets, so they are in the command.
fn entry(program: &str, variables: &[(&str, String)]) -> String {
    let mut command = exec_quote(program);
    if !variables.is_empty() {
        let set: Vec<_> = variables
            .iter()
            .map(|(name, value)| exec_quote(&format!("{name}={value}")))
            .collect();
        command = format!("env {} {command}", set.join(" "));
    }
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Gage\n\
         Comment=Search your coding agent sessions\n\
         Exec={command}\n\
         Icon=gage\n\
         Terminal=false\n\
         StartupNotify=false\n\
         Categories=Development;\n"
    )
}

/// `text` as one word of an `Exec` line. The quoting of the line is within
/// that of a string in the file, so a backslash is there four times.
fn exec_quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_sets_what_the_shell_set() {
        let line = |variables: &[(&str, String)]| {
            let entry = entry("/bin/gage-tray", variables);
            let mut lines = entry.lines();
            lines.find(|l| l.starts_with("Exec=")).unwrap().to_string()
        };
        assert_eq!(line(&[]), r#"Exec="/bin/gage-tray""#);
        assert_eq!(
            line(&[("GAGE_HOME", "/a b".to_string())]),
            r#"Exec=env "GAGE_HOME=/a b" "/bin/gage-tray""#
        );
    }

    #[test]
    fn a_path_is_one_word_of_the_entry() {
        assert_eq!(
            exec_quote(r"/home/a b/100%/$x\y"),
            r#""/home/a b/100%%/\\$x\\\\y""#
        );
    }
}

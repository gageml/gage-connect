//! What is particular to a user of Windows: the account, the programs that
//! are installed for it, and how arguments are written.

use std::env;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, bail};
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
use windows::core::PWSTR;
use windows_registry::{CURRENT_USER, Type};

/// The user as Windows names them, such as `BOX\ada`.
pub fn account() -> anyhow::Result<String> {
    let mut name = [0; 512];
    let mut size = name.len() as u32;
    // SAFETY: the size is that of the buffer
    let is_known =
        unsafe { GetUserNameExW(NameSamCompatible, Some(PWSTR(name.as_mut_ptr())), &mut size) };
    if !is_known {
        return Err(io::Error::last_os_error()).context("asking for the user's name");
    }
    let name = name.get(..size as usize).context("the name is too long")?;
    String::from_utf16(name).context("reading the user's name")
}

/// The arguments that have the applet's program set `variables`.
pub fn set_arguments(variables: &[(&str, String)]) -> Vec<String> {
    variables
        .iter()
        .flat_map(|(name, value)| ["--set".to_string(), format!("{name}={value}")])
        .collect()
}

/// `arguments` as one line, which programs split again by the rules of the
/// C runtime.
pub fn command_line(arguments: &[String]) -> String {
    let quoted: Vec<_> = arguments.iter().map(|a| quote(a)).collect();
    quoted.join(" ")
}

/// A backslash stands for itself unless a quotation mark follows.
fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '\n', '"']) {
        return argument.to_string();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0;
    for c in argument.chars() {
        if c == '"' {
            quoted.push_str(&"\\".repeat(backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        quoted.push(c);
    }
    quoted.push_str(&"\\".repeat(backslashes));
    quoted.push('"');
    quoted
}

/// What the name of a program ends with once the installer put another in
/// its place. Windows does not delete a program that runs.
const REPLACED: &str = "old";

/// Delete the programs that an upgrade replaced. One that still runs stays
/// until the next time.
pub fn remove_replaced(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == REPLACED)
            && let Err(e) = fs::remove_file(&path)
            && e.kind() != io::ErrorKind::PermissionDenied
        {
            return Err(e);
        }
    }
    Ok(())
}

/// Remove this program, which runs, and what was installed with it.
pub fn remove_programs(applet: &Path) -> anyhow::Result<()> {
    let program = env::current_exe().context("finding this program")?;
    let dir = program.parent().context("finding the directory")?;
    match fs::remove_file(applet) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", applet.display()));
        }
        _ => {}
    }
    remove_replaced(dir).with_context(|| format!("cleaning up {}", dir.display()))?;
    self_replace::self_delete_outside_path(dir).context("removing this program")?;
    let is_empty = fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none());
    if is_empty {
        fs::remove_dir(dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    remove_from_path(dir)
}

/// Remove `dir` from the directories where the user's shells look for
/// programs, as the installer added it.
fn remove_from_path(dir: &Path) -> anyhow::Result<()> {
    let changing = "changing the user's Path";
    let Some(dir) = dir.to_str() else {
        bail!("{} is not UTF-8", dir.display());
    };
    let key = CURRENT_USER
        .options()
        .read()
        .write()
        .open("Environment")
        .context(changing)?;
    let Ok(value) = key.get_value("Path") else {
        return Ok(());
    };
    let kind = value.ty();
    let path = String::try_from(value).context(changing)?;
    let left = without(&path, dir);
    if left == path {
        return Ok(());
    }
    // The kind says whether names such as %USERPROFILE% are replaced.
    if kind == Type::ExpandString {
        key.set_expand_string("Path", left).context(changing)
    } else {
        key.set_string("Path", left).context(changing)
    }
}

fn without(path: &str, dir: &str) -> String {
    let dir = dir.trim_end_matches('\\');
    let left: Vec<_> = path
        .split(';')
        .filter(|d| !d.trim_end_matches('\\').eq_ignore_ascii_case(dir))
        .collect();
    left.join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_has_an_account() {
        let account = account().unwrap();
        assert_eq!(account.split('\\').count(), 2, "{account}");
    }

    #[test]
    fn arguments_are_split_as_they_were() {
        assert_eq!(quote(r"C:\a\b"), r"C:\a\b");
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn only_the_directory_is_removed_from_the_path() {
        let path = r"C:\a;C:\Gage\;%X%\b;";
        assert_eq!(without(path, r"c:\gage"), r"C:\a;%X%\b;");
        assert_eq!(without(path, r"C:\other"), path);
    }
}

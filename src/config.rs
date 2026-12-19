//! The parts of the user's Gage config that this program reads, from
//! `<gage home>/config.toml`. Gage reads the same file.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use gage_connect::connection;
use serde::Deserialize;
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::wire::check_site;

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    site: SiteConfig,
    /// The sources the user named, each as `SCHEME:PATH` or a scheme
    /// alone.
    pub native: BTreeMap<String, String>,
    pub connect: ConnectConfig,
}

/// What the user chose in setup.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct ConnectConfig {
    /// The names of the sources whose sessions are copied. All are when
    /// this is not set.
    pub sources: Option<Vec<String>>,
    /// Only sessions that changed since this time are copied. All are when
    /// it is not set.
    pub since: Option<DateTime<FixedOffset>>,
}

impl ConnectConfig {
    /// Write this as the `[connect]` section of the config at `path`, and
    /// leave the rest of the file as the user has it.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        edit(path, |document| {
            let section = document
                .entry("connect")
                .or_insert(Item::Table(Table::new()))
                .as_table_like_mut()
                .context("connect is not a section")?;
            match &self.sources {
                Some(names) => section.insert("sources", value(names.iter().collect::<Array>())),
                None => section.remove("sources"),
            };
            match &self.since {
                Some(since) => section.insert(
                    "since",
                    value(since.to_rfc3339_opts(SecondsFormat::Secs, false)),
                ),
                None => section.remove("since"),
            };
            Ok(())
        })
    }
}

/// Write `name` as the name of this site in the config at `path`, and leave
/// the rest of the file as the user has it.
pub fn save_site(path: &Path, name: &str) -> anyhow::Result<()> {
    check_site(name).map_err(|reason| anyhow!(reason))?;
    edit(path, |document| {
        document
            .entry("site")
            .or_insert(Item::Table(Table::new()))
            .as_table_like_mut()
            .context("site is not a section")?
            .insert("name", value(name));
        Ok(())
    })
}

/// Change the TOML file at `path` with `change`, which starts with an empty
/// document when there is no file. What it does not touch stays as it is.
pub fn edit(
    path: &Path,
    change: impl FnOnce(&mut DocumentMut) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let reading = || format!("reading {}", path.display());
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(reading),
    };
    let mut document: DocumentMut = text.parse().with_context(reading)?;
    change(&mut document).with_context(reading)?;
    let writing = || format!("writing {}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(writing)?;
    }
    fs::write(path, document.to_string()).with_context(writing)
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(default)]
struct SiteConfig {
    name: Option<String>,
}

impl Config {
    /// The config at `path`. A missing file is an empty config.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// The name of this site: `name` under `[site]` when set, otherwise
    /// `user@hostname`.
    pub fn site(&self) -> anyhow::Result<String> {
        let name = match &self.site.name {
            Some(name) => name.clone(),
            None => default_site(env::var_os(USER).as_deref(), &gethostname::gethostname())
                .context("the user and host are not known: set name under [site] in the config")?,
        };
        check_site(&name).map_err(|reason| anyhow!(reason))?;
        Ok(name)
    }
}

/// The variable with the name of the user.
const USER: &str = if cfg!(windows) { "USERNAME" } else { "USER" };

fn default_site(user: Option<&OsStr>, hostname: &OsStr) -> Option<String> {
    let (user, hostname) = (user?.to_str()?, hostname.to_str()?);
    (!user.is_empty() && !hostname.is_empty()).then(|| format!("{user}@{hostname}"))
}

/// Where the config is: `config.toml` in the Gage home.
pub fn path() -> PathBuf {
    connection::gage_home().join("config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> anyhow::Result<Config> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, text).unwrap();
        Config::load(&path)
    }

    #[test]
    fn the_configured_site_is_used_and_other_settings_are_ignored() {
        let config = load("[store]\npath = \"x\"\n[site]\nname = \"me@work\"\n").unwrap();
        assert_eq!(config.site().unwrap(), "me@work");
    }

    #[test]
    fn saved_choices_load_back_and_leave_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home/config.toml");
        let mut choices = ConnectConfig {
            sources: Some(vec!["claude".to_string(), "pi".to_string()]),
            since: Some(DateTime::parse_from_rfc3339("2026-11-28T09:30:00+01:00").unwrap()),
        };
        choices.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap().connect, choices);

        let rest = "# mine\n[site]\nname = \"work\" # not home\n";
        fs::write(&path, rest).unwrap();
        choices.save(&path).unwrap();
        choices.sources = Some(vec!["pi".to_string()]);
        choices.since = None;
        choices.save(&path).unwrap();
        assert!(fs::read_to_string(&path).unwrap().starts_with(rest));
        let config = Config::load(&path).unwrap();
        assert_eq!(config.connect, choices);
        assert_eq!(config.site().unwrap(), "work");
    }

    #[test]
    fn a_saved_site_loads_back_and_leaves_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("home/config.toml");
        save_site(&path, "work").unwrap();
        assert_eq!(Config::load(&path).unwrap().site().unwrap(), "work");

        let rest = "# mine\n[connect]\nsources = [\"pi\"] # one\n";
        fs::write(&path, format!("{rest}[site]\nname = \"work\"\n")).unwrap();
        save_site(&path, "home").unwrap();
        assert!(fs::read_to_string(&path).unwrap().starts_with(rest));
        let config = Config::load(&path).unwrap();
        assert_eq!(config.site().unwrap(), "home");
        assert_eq!(config.connect.sources, Some(vec!["pi".to_string()]));

        assert!(save_site(&path, " ").is_err());
        assert_eq!(Config::load(&path).unwrap().site().unwrap(), "home");
    }

    #[test]
    fn the_default_site_is_user_at_hostname() {
        let site =
            |user: Option<&str>, host: &str| default_site(user.map(OsStr::new), host.as_ref());
        assert_eq!(site(Some("ada"), "box").unwrap(), "ada@box");
        assert_eq!(site(None, "box"), None);
        assert_eq!(site(Some(""), "box"), None);
    }

    #[test]
    fn a_site_that_is_not_one_line_is_refused() {
        for name in ["", " ", "a\\nb"] {
            let config = load(&format!("[site]\nname = \"{name}\"\n")).unwrap();
            assert!(config.site().is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_missing_config_is_empty_and_a_broken_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::load(&dir.path().join("none.toml")).unwrap();
        assert!(config.native.is_empty());
        assert!(load("[site").is_err());
    }
}

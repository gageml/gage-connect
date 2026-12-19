//! The version of this program, and the latest one released.

use std::time::Duration;

use anyhow::{Context, anyhow};
use ureq::Agent;
use ureq::http::header;

/// A development build and a pre-release build are given their version
/// when they are built: the version in `Cargo.toml`, then `+dev.` or
/// `+pre.` and the commit.
pub const INSTALLED: &str = match option_env!("GAGE_DEV_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// What marks the version of a development build.
const DEV: &str = "+dev.";

/// What marks the version of a pre-release build.
const PRE: &str = "+pre.";

/// The page of the latest release, which redirects to that of its tag.
/// GitHub passes over prereleases here. Its API has the same answer, and
/// limits how many requests one network can make in an hour.
const LATEST_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");

const INSTALL: &str = "curl -fsSL https://gage.io/connect.sh | bash";

/// The version is worth only a short wait.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Ask GitHub for the latest released version.
pub fn latest() -> anyhow::Result<String> {
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(concat!("gage-connect/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let response = agent
        .head(LATEST_URL)
        .call()
        .context("github.com did not answer")?;
    response
        .headers()
        .get(header::LOCATION)
        .and_then(|location| version_at(location.to_str().ok()?))
        .ok_or_else(|| anyhow!("github.com answered {}", response.status().as_u16()))
}

/// The version whose release page is at `url`.
fn version_at(url: &str) -> Option<String> {
    let (_, version) = url.split_once("/releases/tag/v")?;
    order(version).map(|_| version.to_string())
}

/// What to tell the user of the `installed` version, given the latest.
pub fn describe(installed: &str, latest: &anyhow::Result<String>) -> String {
    let latest = match latest {
        Ok(latest) => latest,
        Err(e) => return format!("{installed} (latest not known: {e:#})"),
    };
    if installed.contains(DEV) {
        format!("{installed} (development build, latest release is {latest})")
    } else if installed.contains(PRE) {
        format!("{installed} (pre-release build, latest release is {latest})")
    } else if installed == latest {
        format!("{installed} (latest)")
    } else if order(installed) < order(latest) {
        format!("{installed} ({latest} is available. Run: {INSTALL})")
    } else {
        format!("{installed} (latest release is {latest})")
    }
}

/// What versions are ordered by. A prerelease comes before its release.
/// Two prereleases of one version are not told apart.
fn order(version: &str) -> Option<(Vec<u64>, bool)> {
    let (numbers, is_release) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, false),
        None => (version, true),
    };
    let numbers: Result<Vec<u64>, _> = numbers.split('.').map(str::parse).collect();
    Some((numbers.ok()?, is_release))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_version_is_compared_with_the_latest() {
        let describe = |installed, latest: &str| describe(installed, &Ok(latest.to_string()));
        assert_eq!(describe("0.2.0", "0.2.0"), "0.2.0 (latest)");
        assert_eq!(
            describe("0.9.0", "0.10.0"),
            format!("0.9.0 (0.10.0 is available. Run: {INSTALL})")
        );
        assert!(describe("0.3.0-rc.1", "0.3.0").contains("is available"));
        assert_eq!(
            describe("0.3.0", "0.2.0"),
            "0.3.0 (latest release is 0.2.0)"
        );
        assert_eq!(
            describe("0.2.1+dev.99024a5", "0.2.1"),
            "0.2.1+dev.99024a5 (development build, latest release is 0.2.1)"
        );
        assert_eq!(
            describe("0.3.0+pre.99024a5", "0.2.1"),
            "0.3.0+pre.99024a5 (pre-release build, latest release is 0.2.1)"
        );
        assert_eq!(
            super::describe("0.2.0", &Err(anyhow!("no answer"))),
            "0.2.0 (latest not known: no answer)"
        );
    }

    #[test]
    fn the_version_is_read_from_where_the_page_leads() {
        let at = |url| version_at(url);
        assert_eq!(
            at("https://github.com/gageml/gage-connect/releases/tag/v0.2.0").as_deref(),
            Some("0.2.0")
        );
        assert_eq!(at("https://github.com/gageml/gage-connect/releases"), None);
        assert_eq!(at("https://github.com/login"), None);
    }
}

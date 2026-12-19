//! GitHub as the party that says who the user is.
//!
//! The device flow needs no browser on this computer and no address
//! GitHub could call back. The program asks for a code and shows it, the
//! user enters it on a GitHub page in any browser, and the program asks
//! GitHub at intervals whether the code was approved.

use std::time::Duration;

use anyhow::{Context, bail};
use serde::Deserialize;
use ureq::Agent;

/// The Gage Connect OAuth app. The id is public: the device flow uses
/// no secret.
const CLIENT_ID: &str = "Ov23liX37VVYfC3KsTk7";

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const USER_URL: &str = "https://api.github.com/user";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// What the token may do beyond telling who the user is. The Gage server
/// reads the user's email address with it, to be able to write to them.
const SCOPE: &str = "user:email";

/// A request that gets no answer in this time fails, so a dead
/// connection cannot hold the dialog.
const TIMEOUT: Duration = Duration::from_secs(30);

/// A code the user approves on GitHub, and what GitHub says about
/// waiting for the approval.
#[derive(Debug, Deserialize)]
pub struct DeviceCode {
    /// Names this request when the program asks about the approval.
    device_code: String,
    /// The code the user enters.
    pub user_code: String,
    /// The page where the user enters it.
    pub verification_uri: String,
    /// Seconds until the code stops working.
    pub expires_in: u64,
    /// Seconds to leave between questions about the approval.
    pub interval: u64,
}

/// What GitHub says about a code's approval.
#[derive(Debug, PartialEq)]
pub enum Approval {
    /// The user has not answered yet.
    Pending,
    /// As `Pending`, and the questions are coming too fast.
    SlowDown,
    /// The user approved. Carries the token that proves it.
    Approved(String),
    /// The user refused.
    Denied,
    /// The code stopped working before the user answered.
    Expired,
}

/// Ask GitHub for a code the user can approve.
pub fn request_device_code() -> anyhow::Result<DeviceCode> {
    let body = post_form(
        DEVICE_CODE_URL,
        &[("client_id", CLIENT_ID), ("scope", SCOPE)],
    )?;
    parse_device_code(&body)
}

/// Ask GitHub whether the user has approved `code`.
pub fn poll_approval(code: &DeviceCode) -> anyhow::Result<Approval> {
    let body = post_form(
        TOKEN_URL,
        &[
            ("client_id", CLIENT_ID),
            ("device_code", &code.device_code),
            ("grant_type", DEVICE_GRANT),
        ],
    )?;
    parse_approval(&body)
}

/// The login name of the user who approved, read with the token the
/// approval gave.
pub fn login(token: &str) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }

    let body = agent()
        .get(USER_URL)
        .header("Accept", "application/vnd.github+json")
        .header("Authorization", format!("Bearer {token}"))
        .call()?
        .body_mut()
        .read_to_string()?;
    let user: User = serde_json::from_str(&body).context("reading GitHub's user reply")?;
    Ok(user.login)
}

fn post_form(url: &str, form: &[(&str, &str)]) -> anyhow::Result<String> {
    let body = agent()
        .post(url)
        .header("Accept", "application/json")
        .send_form(form.iter().copied())?
        .body_mut()
        .read_to_string()?;
    Ok(body)
}

fn agent() -> Agent {
    Agent::new_with_config(
        Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .user_agent(concat!("gage-connect/", env!("CARGO_PKG_VERSION")))
            .build(),
    )
}

fn parse_device_code(body: &str) -> anyhow::Result<DeviceCode> {
    serde_json::from_str(body).context("reading GitHub's code reply")
}

/// GitHub answers a question about an approval with status 200 either
/// way: a token when approved, and otherwise an `error` that names the
/// state.
fn parse_approval(body: &str) -> anyhow::Result<Approval> {
    #[derive(Deserialize)]
    struct Reply {
        access_token: Option<String>,
        error: Option<String>,
        error_description: Option<String>,
    }

    let reply: Reply = serde_json::from_str(body).context("reading GitHub's approval reply")?;
    if let Some(token) = reply.access_token {
        return Ok(Approval::Approved(token));
    }
    match reply.error.as_deref() {
        Some("authorization_pending") => Ok(Approval::Pending),
        Some("slow_down") => Ok(Approval::SlowDown),
        Some("access_denied") => Ok(Approval::Denied),
        Some("expired_token") => Ok(Approval::Expired),
        Some(error) => bail!(
            "GitHub refused the request: {}",
            reply.error_description.as_deref().unwrap_or(error)
        ),
        None => bail!("GitHub sent neither a token nor an error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_reply_gives_the_code_and_the_page() {
        let code = parse_device_code(
            r#"{"device_code":"d","user_code":"816C-7636",
                "verification_uri":"https://github.com/login/device",
                "expires_in":899,"interval":5}"#,
        )
        .unwrap();
        assert_eq!(code.user_code, "816C-7636");
        assert_eq!(code.verification_uri, "https://github.com/login/device");
        assert_eq!((code.expires_in, code.interval), (899, 5));
    }

    #[test]
    fn a_token_means_approved() {
        let approval = parse_approval(r#"{"access_token":"t","token_type":"bearer"}"#).unwrap();
        assert_eq!(approval, Approval::Approved("t".to_string()));
    }

    #[test]
    fn each_waiting_and_ending_state_is_told_apart() {
        let state = |error: &str| parse_approval(&format!(r#"{{"error":"{error}"}}"#)).unwrap();
        assert_eq!(state("authorization_pending"), Approval::Pending);
        assert_eq!(state("slow_down"), Approval::SlowDown);
        assert_eq!(state("access_denied"), Approval::Denied);
        assert_eq!(state("expired_token"), Approval::Expired);
    }

    #[test]
    fn an_unknown_error_fails_with_its_description() {
        let err = parse_approval(
            r#"{"error":"device_flow_disabled","error_description":"Device Flow is off"}"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("Device Flow is off"), "{err}");
    }
}

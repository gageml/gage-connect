//! Requests to a Gage server.

use std::time::Duration;

use anyhow::{Context, bail};
use ureq::Agent;

use crate::wire::{Answer, Deleted, LoggedIn, Login, Query, Status};

/// A request that gets no answer in this time fails.
const TIMEOUT: Duration = Duration::from_secs(60);

const DELETE_TIMEOUT: Duration = Duration::from_secs(600);

/// A Gage server.
pub struct Client {
    server: String,
    agent: Agent,
}

impl Client {
    /// A client of the server at `server`, such as
    /// `http://127.0.0.1:3000`.
    pub fn new(server: &str) -> Self {
        let agent = Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .user_agent(concat!("gage-connect/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self {
            server: server.trim_end_matches('/').to_string(),
            agent,
        }
    }

    pub fn agent(&self) -> &Agent {
        &self.agent
    }

    /// The server's base URL, without a trailing slash.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// Exchange what proves the user for a secret of this server, or `None`
    /// when the server does not accept the proof.
    pub fn login(&self, login: &Login) -> anyhow::Result<Option<LoggedIn>> {
        let url = self.url("auth");
        let mut response = self
            .agent
            .post(&url)
            .send_json(login)
            .with_context(|| format!("asking {url}"))?;
        match response.status().as_u16() {
            200 => Ok(Some(response.body_mut().read_json()?)),
            401 => Ok(None),
            // The user is who they say, and the server has disabled them.
            403 => bail!("your account on {} is disabled", self.server),
            status => bail!("{url} answered {status}"),
        }
    }

    /// Have the server forget `secret`. A secret it does not know is
    /// already forgotten.
    pub fn logout(&self, secret: &str) -> anyhow::Result<()> {
        let url = self.url("auth");
        let response = self
            .agent
            .delete(&url)
            .header("Authorization", format!("Bearer {secret}"))
            .call()
            .with_context(|| format!("asking {url}"))?;
        match response.status().as_u16() {
            204 | 401 => Ok(()),
            status => bail!("{url} answered {status}"),
        }
    }

    /// Ask the server who `secret` proves. `None` is a refusal, which is
    /// also the answer when no secret is sent.
    pub fn status(&self, secret: Option<&str>) -> anyhow::Result<Option<String>> {
        let url = self.url("auth");
        let mut request = self.agent.get(&url);
        if let Some(secret) = secret {
            request = request.header("Authorization", format!("Bearer {secret}"));
        }
        let mut response = request
            .call()
            .with_context(|| format!("{} did not answer", self.server))?;
        match response.status().as_u16() {
            200 => Ok(Some(response.body_mut().read_json::<Status>()?.login)),
            401 => Ok(None),
            status => bail!("{url} answered {status}"),
        }
    }

    /// Delete all that the user `secret` proves has sent, from every site.
    /// Returns how many sessions there were.
    pub fn delete_data(&self, secret: &str) -> anyhow::Result<usize> {
        let url = self.url("data");
        // Deleting many files takes longer than other requests.
        let mut response = self
            .agent
            .delete(&url)
            .config()
            .timeout_global(Some(DELETE_TIMEOUT))
            .build()
            .header("Authorization", format!("Bearer {secret}"))
            .call()
            .with_context(|| format!("{} did not answer", self.server))?;
        match response.status().as_u16() {
            200 => Ok(response.body_mut().read_json::<Deleted>()?.sessions),
            401 => bail!(not_logged_in(&self.server)),
            status => bail!("{url} answered {status}"),
        }
    }

    /// Run a query over the sessions of the user `secret` proves.
    pub fn query(&self, secret: &str, query: &Query) -> anyhow::Result<Answer> {
        let mut response = self
            .agent
            .post(self.url("query"))
            .header("Authorization", format!("Bearer {secret}"))
            .send_json(query)
            .with_context(|| format!("{} did not answer", self.server))?;
        let status = response.status().as_u16();
        // A result can be longer than the default limit on an answer.
        let body = response.body_mut().with_config().limit(u64::MAX);
        match status {
            200 => Ok(body.read_json()?),
            401 => bail!(not_logged_in(&self.server)),
            // What is wrong with the query
            400 => bail!(body.read_to_string()?),
            status => bail!("{} answered {status}", self.server),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}/v1/{path}", self.server)
    }
}

/// What to say when `server` does not accept this computer's login.
pub fn not_logged_in(server: &str) -> String {
    format!("not logged in to {server}. Run: gage-connect auth login")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_server::{FakeServer, GITHUB_TOKEN, SECRET};

    #[test]
    fn a_login_gives_a_secret_that_says_who_the_user_is() {
        let client = FakeServer::start().client();
        let login = |token: &str| {
            client.login(&Login::GitHub {
                github_token: token.to_string(),
                name: Some("box".to_string()),
            })
        };
        let logged_in = login(GITHUB_TOKEN).unwrap().unwrap();
        assert_eq!(logged_in.login, "octocat");
        let status = client.status(Some(&logged_in.secret)).unwrap();
        assert_eq!(status.as_deref(), Some("octocat"));
        assert!(login("bad").unwrap().is_none());
    }

    #[test]
    fn a_login_to_a_disabled_account_says_so() {
        let server = FakeServer::start();
        let client = server.client();
        server.answer_all_with(Some(403));
        let login = Login::GitHub {
            github_token: GITHUB_TOKEN.to_string(),
            name: None,
        };
        let error = client.login(&login).err().unwrap().to_string();
        assert!(error.ends_with("is disabled"), "{error}");
    }

    #[test]
    fn a_login_names_the_computer_when_it_has_a_name() {
        let named = Login::GitHub {
            github_token: "t".to_string(),
            name: Some("box".to_string()),
        };
        let unnamed = Login::GitHub {
            github_token: "t".to_string(),
            name: None,
        };
        assert_eq!(
            serde_json::to_string(&named).unwrap(),
            r#"{"github_token":"t","name":"box"}"#
        );
        assert_eq!(
            serde_json::to_string(&unnamed).unwrap(),
            r#"{"github_token":"t"}"#
        );
    }

    #[test]
    fn a_refusal_is_not_a_failure() {
        let server = FakeServer::start();
        let client = server.client();
        assert_eq!(client.status(None).unwrap(), None);
        assert_eq!(client.status(Some("wrong")).unwrap(), None);
        server.answer_all_with(Some(500));
        assert!(client.status(Some(SECRET)).is_err());
        assert!(Client::new("http://127.0.0.1:1").status(None).is_err());
    }

    #[test]
    fn deleting_data_needs_the_login() {
        let client = FakeServer::start().client();
        assert_eq!(client.delete_data(SECRET).unwrap(), 0);
        assert!(client.delete_data("wrong").is_err());
    }
}

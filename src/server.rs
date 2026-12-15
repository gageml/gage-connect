//! Where the Gage server is.

use std::env;
use std::ffi::OsString;

/// The server a development build talks to.
const DEFAULT_URL: &str = "http://localhost:3000";

/// Names another server in place of the default.
const URL_VAR: &str = "GAGE_SERVER_URL";

/// The server's base URL, without a trailing slash: `GAGE_SERVER_URL`
/// when set, otherwise the default.
pub fn url() -> String {
    url_from(env::var_os(URL_VAR))
}

fn url_from(value: Option<OsString>) -> String {
    let value = value.and_then(|v| v.into_string().ok());
    match value.as_deref().map(|v| v.trim().trim_end_matches('/')) {
        Some(url) if !url.is_empty() => url.to_string(),
        _ => DEFAULT_URL.to_string(),
    }
}

/// The server's MCP endpoint, which a coding agent queries.
pub fn mcp_url(server: &str) -> String {
    format!("{server}/mcp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_server_is_used_when_none_is_named() {
        assert_eq!(url_from(None), DEFAULT_URL);
        assert_eq!(url_from(Some(OsString::from("  "))), DEFAULT_URL);
    }

    #[test]
    fn a_named_server_loses_its_trailing_slash() {
        let named = Some(OsString::from("https://gage.example/"));
        assert_eq!(url_from(named), "https://gage.example");
    }

    #[test]
    fn the_mcp_endpoint_is_under_the_server() {
        assert_eq!(
            mcp_url("http://localhost:3000"),
            "http://localhost:3000/mcp"
        );
    }
}

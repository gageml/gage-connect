//! Where the Gage server is.

/// The server a new user connects to.
const DEFAULT_URL: &str = "https://gage.io";

/// What the same server was called at first. A computer that logged in then
/// has this name in its files and in the configs of its agents.
const EARLIER_URL: &str = "https://app.gage.io";

/// The present name of the server at `url`, without a trailing slash.
pub fn current(url: &str) -> &str {
    match url.trim().trim_end_matches('/') {
        EARLIER_URL => DEFAULT_URL,
        url => url,
    }
}

/// The server's base URL, without a trailing slash: the one `named` on
/// the command line or in the environment, otherwise the one this computer
/// is `logged_in` to, otherwise the default.
pub fn url(named: Option<&str>, logged_in: Option<&str>) -> String {
    [named, logged_in]
        .into_iter()
        .flatten()
        .map(current)
        .find(|url| !url.is_empty())
        .unwrap_or(DEFAULT_URL)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_server_comes_before_the_one_logged_in_to() {
        let (named, logged_in) = ("https://named.example/", "https://gage.example");
        assert_eq!(url(Some(named), Some(logged_in)), "https://named.example");
        assert_eq!(url(None, Some(logged_in)), logged_in);
        assert_eq!(url(Some(" "), Some(logged_in)), logged_in);
        assert_eq!(url(Some(""), None), DEFAULT_URL);
        assert_eq!(url(None, None), DEFAULT_URL);
    }

    #[test]
    fn the_earlier_name_of_the_server_is_the_present_one() {
        assert_eq!(url(Some("https://app.gage.io/"), None), DEFAULT_URL);
        assert_eq!(url(None, Some(EARLIER_URL)), DEFAULT_URL);
    }
}

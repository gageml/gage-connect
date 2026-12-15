//! Where the Gage server is.

/// The server a new user connects to.
const DEFAULT_URL: &str = "https://app.gage.io";

/// The server's base URL, without a trailing slash: the one `named` on
/// the command line or in the environment, otherwise the one this computer
/// is `logged_in` to, otherwise the default.
pub fn url(named: Option<&str>, logged_in: Option<&str>) -> String {
    [named, logged_in]
        .into_iter()
        .flatten()
        .map(|url| url.trim().trim_end_matches('/'))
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
}

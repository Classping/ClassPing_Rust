//! Online classes: the meeting link behind the Join button.
//!
//! Port of `normalizeMeetingUrl` and `meetingUrlError` from the web's
//! `lib/online-class.ts`. The `url` crate implements the same WHATWG rules as
//! the browser's `new URL()`, so a pasted link normalises to the same text.

use url::Url;

pub const MAX_MEETING_URL: usize = 2048;

/// A link that's safe to put behind a Join button, normalised, or `None`.
pub fn normalize_meeting_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.len() > MAX_MEETING_URL || text.chars().any(char::is_whitespace) {
        return None;
    }
    // A scheme-less paste ("zoom.us/j/1") gets https; any other scheme is kept
    // as typed so the protocol check below can refuse it.
    let text = if has_scheme(text) {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let url = Url::parse(&text).ok()?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return None;
    }
    let host = url.host_str()?;
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url.into())
}

/// The web's `/^[a-z][a-z0-9+.-]*:/i`.
fn has_scheme(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// The form's message for a link that won't do; `None` when fine or empty.
pub fn meeting_url_error(raw: &str) -> Option<&'static str> {
    if raw.trim().is_empty() || normalize_meeting_url(raw).is_some() {
        return None;
    }
    Some("That doesn't look like a meeting link. Paste the full address, like https://zoom.us/j/123456.")
}

#[cfg(test)]
mod tests {
    use super::*;

    // lib/online-class.test.ts
    #[test]
    fn accepts_http_links_and_scheme_less_pastes() {
        assert_eq!(
            normalize_meeting_url("https://zoom.us/j/123?pwd=x").as_deref(),
            Some("https://zoom.us/j/123?pwd=x")
        );
        assert_eq!(
            normalize_meeting_url("  meet.google.com/abc-defg-hij ").as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(
            normalize_meeting_url("http://school.edu/live").as_deref(),
            Some("http://school.edu/live")
        );
    }

    #[test]
    fn refuses_anything_that_could_not_be_a_safe_join_button() {
        let long = format!("https://a.co/{}", "x".repeat(2100));
        for bad in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "ftp://files.example.com",
            "https://zoom",
            "not a link",
            "https://user:pass@zoom.us/j/1",
            "",
            long.as_str(),
        ] {
            assert_eq!(normalize_meeting_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn error_only_for_a_bad_non_empty_link() {
        assert_eq!(meeting_url_error(""), None);
        assert_eq!(meeting_url_error("zoom.us/j/1"), None);
        assert!(
            meeting_url_error("javascript:alert(1)")
                .unwrap()
                .contains("meeting link")
        );
    }
}

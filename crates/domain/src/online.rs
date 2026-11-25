//! Online classes: the meeting link behind the Join button.
//!
//! Port of the web's `lib/online-class.ts`: `normalizeMeetingUrl`,
//! `meetingUrlError`, `meetingProvider`, `joinLabel` and the join window
//! (`isJoinOpen`, `joinableNow`). The `url` crate implements the same WHATWG
//! rules as the browser's `new URL()`, so a pasted link normalises to the
//! same text. Check-in reminders for self-paced classes belong with the
//! reminder scheduler (phase 4a).

use url::Url;

use crate::meetings::Meeting;
use crate::model::DayIndex;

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
    let mut url = Url::parse(&text).ok()?;
    // The `url` crate leaves `^` raw in the path, but browsers (and so the
    // web app), iOS and Android all store it as `%5E`. Encoding it here keeps
    // every app writing the same link (parity contract `meeting-links`,
    // case `caret-in-path`). Only the path: the web keeps `^` in the query.
    if url.path().contains('^') {
        let path = url.path().replace('^', "%5E");
        url.set_path(&path);
    }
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

/// "Zoom", "Google Meet", "Teams", "Webex", or `None` for any other host.
pub fn meeting_provider(url: &str) -> Option<&'static str> {
    let host = Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    let is = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    if is("zoom.us") || is("zoom.com") {
        Some("Zoom")
    } else if is("meet.google.com") {
        Some("Google Meet")
    } else if is("teams.microsoft.com") || is("teams.live.com") {
        Some("Teams")
    } else if is("webex.com") {
        Some("Webex")
    } else {
        None
    }
}

/// "Join on Zoom", or plain "Join class" for an unrecognised host.
pub fn join_label(url: &str) -> String {
    meeting_provider(url).map_or_else(|| "Join class".into(), |p| format!("Join on {p}"))
}

/// Minutes before a meeting starts that "Join" appears.
pub const JOIN_LEAD_MINUTES: i32 = 10;

/// Is the meeting joinable at `mins` past midnight on `day`? From ten
/// minutes before it starts until it ends: the moments a student actually
/// reaches for the link.
pub fn is_join_open(m: &Meeting<'_>, day: DayIndex, mins: i32) -> bool {
    m.meets_on(day) && mins >= i32::from(m.start) - JOIN_LEAD_MINUTES && mins < i32::from(m.end)
}

/// The meeting to offer "Join" for right now, among classes with a link: the
/// one in progress first (the latest to have started), else the soonest
/// about to start.
pub fn joinable_now<'a>(meetings: &[Meeting<'a>], day: DayIndex, mins: i32) -> Option<Meeting<'a>> {
    let open: Vec<&Meeting<'a>> = meetings
        .iter()
        .filter(|m| m.class.meeting_url.is_some() && is_join_open(m, day, mins))
        .collect();
    let live = open
        .iter()
        .filter(|m| mins >= i32::from(m.start))
        .max_by_key(|m| m.start);
    live.or_else(|| open.iter().min_by_key(|m| m.start))
        .map(|m| (*m).clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meetings::expand;
    use crate::model::ClassItem;

    // Parity contract `meeting-links`, case `caret-in-path`: iOS, Android and
    // the web store `^` in the path as `%5E`; desktop used to keep it raw, so
    // the same class could sync two different links.
    #[test]
    fn encodes_a_caret_in_the_path_like_the_other_apps() {
        assert_eq!(
            normalize_meeting_url("https://example.edu/my/room^1").as_deref(),
            Some("https://example.edu/my/room%5E1")
        );
        // An escape that's already there is kept, not encoded twice.
        assert_eq!(
            normalize_meeting_url("https://example.edu/my/room%5E1").as_deref(),
            Some("https://example.edu/my/room%5E1")
        );
    }

    #[test]
    fn names_the_provider_on_the_button() {
        assert_eq!(join_label("https://us02web.zoom.us/j/1"), "Join on Zoom");
        assert_eq!(join_label("https://meet.google.com/x"), "Join on Google Meet");
        assert_eq!(join_label("https://teams.microsoft.com/l/x"), "Join on Teams");
        assert_eq!(join_label("https://school.edu/live"), "Join class");
        // A look-alike host isn't the real thing.
        assert_eq!(join_label("https://zoom.us.evil.com/j/1"), "Join class");
    }

    fn online(id: &str, start: u16, end: u16, url: Option<&str>) -> ClassItem {
        ClassItem {
            days: vec![DayIndex::MONDAY, DayIndex::new(2).unwrap()],
            start,
            end,
            meeting_url: url.map(str::to_owned),
            ..ClassItem::new(id, id)
        }
    }

    #[test]
    fn opens_ten_minutes_early_and_closes_when_the_class_ends() {
        let c = online("m", 9 * 60, 10 * 60 + 15, Some("https://zoom.us/j/1"));
        let m = &expand([&c])[0];
        let mon = DayIndex::MONDAY;
        assert!(!is_join_open(m, mon, 8 * 60 + 49));
        assert!(is_join_open(m, mon, 8 * 60 + 50));
        assert!(is_join_open(m, mon, 10 * 60 + 14));
        assert!(!is_join_open(m, mon, 10 * 60 + 15));
        assert!(!is_join_open(m, DayIndex::new(1).unwrap(), 9 * 60 + 30));
    }

    #[test]
    fn prefers_the_class_in_progress_and_ignores_classes_without_a_link() {
        let now_class = online("m", 9 * 60, 10 * 60 + 15, Some("https://zoom.us/j/1"));
        let next = online("next", 10 * 60 + 20, 11 * 60, Some("https://zoom.us/j/2"));
        let no_link = online("none", 9 * 60, 10 * 60 + 15, None);
        let all = expand([&next, &now_class, &no_link]);
        let mon = DayIndex::MONDAY;
        assert_eq!(
            joinable_now(&all, mon, 10 * 60 + 12).map(|m| m.class.id.clone()),
            Some("m".into())
        );
        assert_eq!(joinable_now(&expand([&no_link]), mon, 9 * 60 + 30), None);
        // Before either starts, the sooner one is offered.
        assert_eq!(
            joinable_now(&all, mon, 8 * 60 + 55).map(|m| m.class.id.clone()),
            Some("m".into())
        );
    }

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

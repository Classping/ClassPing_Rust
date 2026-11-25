//! Online classes: the meeting link behind the Join button.
//!
//! Port of the web's `lib/online-class.ts`: `normalizeMeetingUrl`,
//! `meetingUrlError`, `meetingProvider`, `joinLabel` and the join window
//! (`isJoinOpen`, `joinableNow`). Check-in reminders for self-paced classes
//! belong with the reminder scheduler (phase 4a).
//!
//! The link is stored as typed (decision C-11). The `url` crate's WHATWG
//! rules lowercase the scheme and host, add "/" to an empty path and leave
//! `| { }` and a stray "%" raw, while iOS and Android keep the link as typed
//! and only encode what a link can't hold. So the link is split and encoded
//! by hand, the same way as Android's `OnlineClass.kt`, and every app stores
//! the same text (parity-agent contract `meeting-links`).

use url::Url;

use crate::meetings::Meeting;
use crate::model::DayIndex;

pub const MAX_MEETING_URL: usize = 2048;

/// RFC 3986 characters allowed raw in the path (the query and fragment also
/// allow `?`).
fn allowed_raw(c: char, in_query: bool) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '-' | '.' | '_' | '~')
        || matches!(
            c,
            '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '='
        )
        || matches!(c, ':' | '@' | '/')
        || (in_query && c == '?')
}

/// A link split into its pieces, with the host already in ASCII.
struct LinkParts<'a> {
    scheme: &'a str,
    has_user_info: bool,
    host: String,
    port: Option<&'a str>,
    rest: &'a str,
}

/// A non-ASCII host ("zoöm.us") in its ASCII (punycode) form; others as typed.
fn ascii_host(host: &str) -> Option<String> {
    if host.is_ascii() {
        return Some(host.to_owned());
    }
    Url::parse(&format!("http://{host}"))
        .ok()?
        .host_str()
        .map(str::to_owned)
}

/// Splits "scheme://authority/rest", or `None` when it isn't shaped like a
/// web address.
fn split_link(text: &str) -> Option<LinkParts<'_>> {
    let (scheme, after) = text.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let authority_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(authority_end);
    let (has_user_info, host_and_port) = match authority.rfind('@') {
        Some(at) => (true, &authority[at + 1..]),
        None => (false, authority),
    };
    // "host" or "host:port", with an optional empty port.
    let (raw_host, port) = match host_and_port.split_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, Some(p)),
        Some(_) => return None,
        None => (host_and_port, None),
    };
    if raw_host.is_empty() {
        return None;
    }
    let host = ascii_host(raw_host)?;
    // An ASCII host name, so "my_school.zoom.us" counts as a host.
    let host_ok = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._~!$&'()*+,;=-".contains(c));
    host_ok.then_some(LinkParts {
        scheme,
        has_user_info,
        host,
        port,
        rest,
    })
}

/// True when `chars[i..]` starts with a "%XX" escape.
fn is_escape_at(chars: &[char], i: usize) -> bool {
    chars[i] == '%'
        && chars.get(i + 1).is_some_and(char::is_ascii_hexdigit)
        && chars.get(i + 2).is_some_and(char::is_ascii_hexdigit)
}

/// Percent-encodes what the path, query and fragment can't hold: "a|b"
/// becomes "a%7Cb", "é" becomes "%C3%A9", and a "%" that doesn't start an
/// escape becomes "%25". Escapes already there are kept, so encoding twice
/// changes nothing (a stored link reads back as the same link).
fn encode_rest(rest: &str) -> String {
    let chars: Vec<char> = rest.chars().collect();
    let mut out = String::with_capacity(rest.len());
    let (mut in_query, mut in_fragment) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // The first "?" starts the query and the first "#" the fragment; a
        // later "#" isn't allowed anywhere, so it falls through and is encoded.
        if c == '?' && !in_query && !in_fragment {
            in_query = true;
            out.push(c);
        } else if c == '#' && !in_fragment {
            in_fragment = true;
            out.push(c);
        } else if is_escape_at(&chars, i) {
            out.extend(&chars[i..i + 3]);
            i += 2;
        } else if allowed_raw(c, in_query || in_fragment) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        i += 1;
    }
    out
}

/// A link that's safe to put behind a Join button, kept as typed apart from
/// encoding (C-11), or `None`.
pub fn normalize_meeting_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    // The length counts UTF-16 units, as the web, iOS and Android do, not
    // bytes, so a link with accents has the same limit everywhere.
    if text.is_empty()
        || text.encode_utf16().count() > MAX_MEETING_URL
        || text.chars().any(char::is_whitespace)
    {
        return None;
    }
    // A scheme-less paste ("zoom.us/j/1") gets https; any other scheme is kept
    // as typed so the protocol check below can refuse it.
    let text = if has_scheme(text) {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let parts = split_link(&text)?;
    let scheme = parts.scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let host = &parts.host;
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return None;
    }
    if parts.has_user_info {
        return None;
    }
    let port = parts.port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!(
        "{}://{host}{port}{}",
        parts.scheme,
        encode_rest(parts.rest)
    ))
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

    // C-11: stored as typed, like iOS's URLComponents, so every app syncs the
    // same string (parity-agent contract `meeting-links`).
    #[test]
    fn stores_links_as_typed_encoding_only_what_a_link_cant_hold() {
        let cases = [
            ("HTTPS://Zoom.US/j/1", "HTTPS://Zoom.US/j/1"),
            ("https://zoom.us", "https://zoom.us"),
            ("https://zoom.us/j/1?pwd=a|b", "https://zoom.us/j/1?pwd=a%7Cb"),
            ("https://zoom.us/j/1?pwd=%zz", "https://zoom.us/j/1?pwd=%25zz"),
            (
                r#"https://teams.microsoft.com/l/meetup-join/19%3ameeting/0?context={"Tid":"x"}"#,
                "https://teams.microsoft.com/l/meetup-join/19%3ameeting/0?context=%7B%22Tid%22:%22x%22%7D",
            ),
            (
                "https://example.edu/live?x=é",
                "https://example.edu/live?x=%C3%A9",
            ),
            ("https://zoöm.us/j/1", "https://xn--zom-tna.us/j/1"),
            ("https://my_school.zoom.us/j/1", "https://my_school.zoom.us/j/1"),
            ("https://zoom.us:8443/j/1#pwd", "https://zoom.us:8443/j/1#pwd"),
        ];
        for (raw, stored) in cases {
            assert_eq!(normalize_meeting_url(raw).as_deref(), Some(stored), "{raw}");
        }
        for bad in ["https://zoom.us:x/j/1", "javascript://zoom.us/x", "https://:1/j"] {
            assert_eq!(normalize_meeting_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn gives_the_same_link_when_a_stored_link_is_read_back() {
        // The sync reads every stored link back through this function, so a
        // second pass must not change it, or old rows would look edited.
        for raw in [
            "https://zoom.us/",
            "https://zoom.us/j/1?pwd=a|b",
            "https://a.co/%E2%9C%93?q=%zz#x#y",
        ] {
            let once = normalize_meeting_url(raw).expect(raw);
            assert_eq!(
                normalize_meeting_url(&once).as_deref(),
                Some(once.as_str()),
                "{raw}"
            );
        }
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

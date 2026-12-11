//! Desktop sign-in (web `lib/desktop-auth.ts`, its tests, and Clerk's native
//! Frontend API contract).
//!
//! The browser return is hostile input: a 256-bit in-memory state is checked
//! once, in constant time, within ten minutes. A verified 60-second ticket is
//! exchanged for Clerk's rotating device token; only that long-lived token is
//! persisted, through `integrations::SecretStore` in the app. Session JWTs are
//! minted as needed and never written to SQLite or logs.

use std::time::Duration;

use serde_json::{Map, Value, json};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
pub const STATE_TTL_MS: i64 = 10 * 60 * 1_000;
pub const STATE_LEN: usize = 64;
pub const MAX_TICKET_LEN: usize = 4_096;
pub const MAX_DEVICE_TOKEN_LEN: usize = 16_384;
pub const REFRESH_EARLY_SECONDS: i64 = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callback {
    pub ticket: String,
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    NotAuthLink,
    Malformed,
    NoPendingSignIn,
    Expired,
    StateMismatch,
}

impl Rejected {
    pub fn message(self) -> &'static str {
        match self {
            Self::Expired => "That sign-in took too long. Press Sign in again.",
            Self::StateMismatch | Self::NoPendingSignIn => {
                "That was from an earlier attempt. Press Sign in again."
            }
            Self::NotAuthLink | Self::Malformed => "Sign-in didn't come back correctly. Press Sign in again.",
        }
    }
}

pub fn new_state() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; STATE_LEN / 2];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn is_state(value: &str) -> bool {
    value.len() == STATE_LEN && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_ticket(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TICKET_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn browser_url(origin: &str, state: &str) -> Result<String, AuthError> {
    if !is_state(state) {
        return Err(AuthError::Invalid("invalid sign-in state".into()));
    }
    let mut url = url::Url::parse(origin).map_err(|_| AuthError::Invalid("invalid app URL".into()))?;
    if url.scheme() != "https" {
        return Err(AuthError::Invalid("the sign-in page must use https".into()));
    }
    url.set_path("/desktop-auth");
    url.set_query(None);
    // `client=native` asks the web for a classping-native:// return; without
    // it the page answers on the Tauri shell's classping:// scheme.
    url.query_pairs_mut()
        .append_pair("state", state)
        .append_pair("client", "native");
    Ok(url.into())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .fold(0_u8, |different, (x, y)| different | (x ^ y))
        == 0
}

pub fn parse_callback(link: &str) -> Result<Callback, Rejected> {
    let url = url::Url::parse(link).map_err(|_| Rejected::NotAuthLink)?;
    if url.scheme() != "classping-native" || url.host_str() != Some("auth") || !matches!(url.path(), "" | "/")
    {
        return Err(Rejected::NotAuthLink);
    }
    let (mut ticket, mut state) = (None, None);
    for (key, value) in url.query_pairs() {
        let slot = match key.as_ref() {
            "ticket" => &mut ticket,
            "state" => &mut state,
            _ => continue,
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err(Rejected::Malformed);
        }
    }
    match (ticket, state) {
        (Some(ticket), Some(state)) if is_ticket(&ticket) && is_state(&state) => {
            Ok(Callback { ticket, state })
        }
        _ => Err(Rejected::Malformed),
    }
}

/// One browser attempt. A mismatch cannot cancel the real attempt, while a
/// success or expiry consumes it so the callback cannot be replayed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingSignIn {
    state: Option<String>,
    started_at_ms: i64,
}

impl PendingSignIn {
    pub fn begin(&mut self, state: String, now_ms: i64) {
        self.state = Some(state);
        self.started_at_ms = now_ms;
    }

    pub fn accept(&mut self, link: &str, now_ms: i64) -> Result<String, Rejected> {
        let callback = parse_callback(link)?;
        let expected = self.state.as_deref().ok_or(Rejected::NoPendingSignIn)?;
        if now_ms.saturating_sub(self.started_at_ms) > STATE_TTL_MS {
            self.state = None;
            return Err(Rejected::Expired);
        }
        if !constant_time_eq(expected.as_bytes(), callback.state.as_bytes()) {
            return Err(Rejected::StateMismatch);
        }
        self.state = None;
        Ok(callback.ticket)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub user_id: String,
    pub email: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub device_token: String,
    pub client_id: String,
    pub session_id: String,
    pub account: Account,
}

impl Credential {
    pub fn to_secret(&self) -> String {
        json!({
            "deviceToken": self.device_token,
            "clientId": self.client_id,
            "sessionId": self.session_id,
            "account": {
                "userId": self.account.user_id,
                "email": self.account.email,
                "displayName": self.account.display_name,
            }
        })
        .to_string()
    }

    pub fn from_secret(raw: &str) -> Result<Self, AuthError> {
        let value: Value =
            serde_json::from_str(raw).map_err(|_| AuthError::Invalid("invalid saved session".into()))?;
        let text = |path: &[&str]| -> Result<String, AuthError> {
            let mut value = &value;
            for key in path {
                value = value
                    .get(*key)
                    .ok_or_else(|| AuthError::Invalid("invalid saved session".into()))?;
            }
            value
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| AuthError::Invalid("invalid saved session".into()))
        };
        let device_token = text(&["deviceToken"])?;
        if !is_device_token(&device_token) {
            return Err(AuthError::Invalid("invalid saved session".into()));
        }
        Ok(Self {
            device_token,
            client_id: text(&["clientId"])?,
            session_id: text(&["sessionId"])?,
            account: Account {
                user_id: text(&["account", "userId"])?,
                email: value
                    .pointer("/account/email")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                display_name: value
                    .pointer("/account/displayName")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionToken {
    pub jwt: String,
    pub expires_at: i64,
    pub user_id: String,
    pub session_id: String,
}

pub fn parse_session_token(jwt: &str) -> Result<SessionToken, AuthError> {
    if !is_ticket(jwt) {
        return Err(AuthError::Invalid("invalid session token".into()));
    }
    let encoded = jwt
        .split('.')
        .nth(1)
        .ok_or_else(|| AuthError::Invalid("invalid session token".into()))?;
    let bytes =
        base64url_decode(encoded).ok_or_else(|| AuthError::Invalid("invalid session token".into()))?;
    let claims: Value =
        serde_json::from_slice(&bytes).map_err(|_| AuthError::Invalid("invalid session token".into()))?;
    let required = |name: &str| {
        claims
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| AuthError::Invalid("invalid session token".into()))
    };
    Ok(SessionToken {
        jwt: jwt.to_owned(),
        expires_at: claims
            .get("exp")
            .and_then(Value::as_i64)
            .filter(|exp| *exp > 0)
            .ok_or_else(|| AuthError::Invalid("invalid session token".into()))?,
        user_id: required("sub")?,
        session_id: required("sid")?,
    })
}

pub fn should_refresh(token: &SessionToken, now_seconds: i64) -> bool {
    token.expires_at <= now_seconds.saturating_add(REFRESH_EARLY_SECONDS)
}

fn base64url_decode(value: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0_u32, 0_u32);
    for byte in value.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn form_encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn is_device_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_DEVICE_TOKEN_LEN
        && !value.bytes().any(|byte| byte.is_ascii_whitespace())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    frontend_api: String,
}

impl Config {
    pub fn from_publishable_key(key: &str) -> Result<Self, AuthError> {
        let encoded = key
            .trim()
            .strip_prefix("pk_live_")
            .or_else(|| key.trim().strip_prefix("pk_test_"))
            .ok_or_else(|| AuthError::Config("Invalid Clerk publishable key".into()))?;
        let decoded = base64url_decode(encoded)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|value| value.strip_suffix('$').map(str::to_owned))
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AuthError::Config("Invalid Clerk publishable key".into()))?;
        Self::from_frontend_api(&format!("https://{decoded}"))
    }

    pub fn from_frontend_api(url: &str) -> Result<Self, AuthError> {
        let parsed = url::Url::parse(url).map_err(|_| AuthError::Config("Invalid Clerk URL".into()))?;
        let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
        if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
            return Err(AuthError::Config("The Clerk URL must use https".into()));
        }
        Ok(Self {
            frontend_api: url.trim_end_matches('/').to_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("{0}")]
    Invalid(String),
}

/// What a failed token refresh means for sync.
///
/// Before this, every refresh error became a network error, so a Clerk
/// session that had ended showed "Offline" forever and never asked the
/// student to sign in again. A 4xx answer (other than 429) is Clerk saying
/// this session can't mint tokens any more; 429 and 5xx are worth retrying.
pub fn refresh_failure(error: AuthError) -> crate::client::SyncError {
    use crate::client::SyncError;
    match error {
        AuthError::Http { status, message } if (400..500).contains(&status) && status != 429 => {
            SyncError::SignedOut(format!("HTTP {status}: {message}"))
        }
        AuthError::Http { status, message } => SyncError::Network(format!("HTTP {status}: {message}")),
        AuthError::Network(message) => SyncError::Network(message),
        AuthError::Config(message) => SyncError::Config(message),
        AuthError::Invalid(message) => SyncError::BadResponse(message),
    }
}

pub struct ClerkClient {
    config: Config,
    agent: ureq::Agent,
}

impl ClerkClient {
    pub fn new(config: Config) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Self { config, agent }
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.config.frontend_api)
    }

    fn finish(mut response: ureq::http::Response<ureq::Body>) -> Result<(Value, Option<String>), AuthError> {
        let status = response.status().as_u16();
        let rotated = response
            .headers()
            .get("Authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_string()
            .map_err(|error| AuthError::Invalid(error.to_string()))?;
        let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            let message = value
                .pointer("/errors/0/long_message")
                .or_else(|| value.pointer("/errors/0/message"))
                .and_then(Value::as_str)
                .unwrap_or("Clerk rejected the request")
                .to_owned();
            return Err(AuthError::Http { status, message });
        }
        Ok((value, rotated))
    }

    pub fn redeem_ticket(&self, ticket: &str) -> Result<Credential, AuthError> {
        if !is_ticket(ticket) {
            return Err(AuthError::Invalid("invalid sign-in ticket".into()));
        }
        let body = format!("strategy=ticket&ticket={}&locale=en-US", form_encode(ticket));
        let response = self
            .agent
            .post(self.endpoint("/v1/client/sign_ins"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body)
            .map_err(|error| AuthError::Network(error.to_string()))?;
        let (value, device_token) = Self::finish(response)?;
        let device_token = device_token
            .filter(|token| is_device_token(token))
            .ok_or_else(|| AuthError::Invalid("Clerk did not return a device token".into()))?;
        parse_redeemed(&value, device_token)
    }

    /// Mint the short-lived JWT Supabase accepts. Clerk may rotate the device
    /// token on every response, so the caller must persist `device_token`
    /// before using the JWT.
    pub fn refresh(&self, credential: &Credential) -> Result<(SessionToken, String), AuthError> {
        let path = format!("/v1/client/sessions/{}/tokens", credential.session_id);
        let response = self
            .agent
            .post(self.endpoint(&path))
            .header("Authorization", &credential.device_token)
            .header("x-clerk-client-id", &credential.client_id)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send("organization_id=")
            .map_err(|error| AuthError::Network(error.to_string()))?;
        let (value, rotated) = Self::finish(response)?;
        let jwt = value
            .get("jwt")
            .and_then(Value::as_str)
            .ok_or_else(|| AuthError::Invalid("Clerk did not return a session token".into()))?;
        let token = parse_session_token(jwt)?;
        if token.user_id != credential.account.user_id || token.session_id != credential.session_id {
            return Err(AuthError::Invalid(
                "Clerk returned a token for another session".into(),
            ));
        }
        let device_token = rotated
            .filter(|value| is_device_token(value))
            .unwrap_or_else(|| credential.device_token.clone());
        Ok((token, device_token))
    }
}

fn parse_redeemed(value: &Value, device_token: String) -> Result<Credential, AuthError> {
    let response = value
        .get("response")
        .and_then(Value::as_object)
        .ok_or_else(|| AuthError::Invalid("invalid Clerk sign-in response".into()))?;
    if response.get("status").and_then(Value::as_str) != Some("complete") {
        return Err(AuthError::Invalid("Clerk did not complete sign-in".into()));
    }
    let session_id = required(response, "created_session_id")?;
    let client = value
        .get("client")
        .and_then(Value::as_object)
        .ok_or_else(|| AuthError::Invalid("invalid Clerk sign-in response".into()))?;
    let client_id = required(client, "id")?;
    let session = client
        .get("sessions")
        .and_then(Value::as_array)
        .and_then(|sessions| {
            sessions
                .iter()
                .find(|session| session.get("id").and_then(Value::as_str) == Some(&session_id))
        })
        .ok_or_else(|| AuthError::Invalid("Clerk did not return the created session".into()))?;
    if session.get("status").and_then(Value::as_str) != Some("active") {
        return Err(AuthError::Invalid("Clerk session is not active".into()));
    }
    let user = session
        .get("user")
        .or_else(|| session.get("public_user_data"))
        .and_then(Value::as_object)
        .ok_or_else(|| AuthError::Invalid("Clerk did not return the signed-in account".into()))?;
    let user_id = required(user, "id")?;
    let email = primary_email(user);
    let first = user.get("first_name").and_then(Value::as_str).unwrap_or_default();
    let last = user.get("last_name").and_then(Value::as_str).unwrap_or_default();
    let display_name = match format!("{first} {last}").trim() {
        "" => linked_google_name(user),
        name => name.to_owned(),
    };
    Ok(Credential {
        device_token,
        client_id,
        session_id,
        account: Account {
            user_id,
            email,
            display_name,
        },
    })
}

/// The linked Google account's name, for an account that has none of its own
/// (iOS `Account.fullName`).
fn linked_google_name(user: &Map<String, Value>) -> String {
    let text = |o: &Value, key: &str| o.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    user.get("external_accounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| text(a, "provider").contains("google"))
        .map(|a| {
            format!("{} {}", text(a, "first_name"), text(a, "last_name"))
                .trim()
                .to_owned()
        })
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

fn required(object: &Map<String, Value>, key: &str) -> Result<String, AuthError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AuthError::Invalid("invalid Clerk sign-in response".into()))
}

fn primary_email(user: &Map<String, Value>) -> String {
    let primary = user.get("primary_email_address_id").and_then(Value::as_str);
    user.get("email_addresses")
        .and_then(Value::as_array)
        .and_then(|emails| {
            emails
                .iter()
                .find(|email| email.get("id").and_then(Value::as_str) == primary)
                .or_else(|| emails.first())
        })
        .and_then(|email| email.get("email_address"))
        .and_then(Value::as_str)
        .or_else(|| user.get("identifier").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use crate::client::SyncError;

    fn http(status: u16) -> AuthError {
        AuthError::Http {
            status,
            message: "Clerk said no".into(),
        }
    }

    #[test]
    fn an_ended_session_is_signed_out_not_offline() {
        for status in [400, 401, 403, 404, 422] {
            let error = super::refresh_failure(http(status));
            assert!(matches!(error, SyncError::SignedOut(_)), "{status}: {error:?}");
            assert!(error.describe().contains("Sign in again"));
            // A forced refresh would only be refused again.
            assert!(!error.is_auth());
        }
    }

    #[test]
    fn busy_or_unreachable_clerk_stays_offline_and_retries() {
        for error in [
            http(429),
            http(500),
            http(503),
            AuthError::Network("timed out".into()),
        ] {
            assert!(matches!(super::refresh_failure(error), SyncError::Network(_)));
        }
    }

    #[test]
    fn a_broken_reply_or_setup_is_not_mistaken_for_sign_out() {
        assert!(matches!(
            super::refresh_failure(AuthError::Invalid("bad json".into())),
            SyncError::BadResponse(_)
        ));
        assert!(matches!(
            super::refresh_failure(AuthError::Config("no key".into())),
            SyncError::Config(_)
        ));
    }

    use super::*;
    use crate::mock::{MockServer, Reply};

    const STATE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    const TICKET: &str = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ1c2VyXzEifQ.c2ln-_";

    fn callback(ticket: &str, state: &str) -> String {
        format!("classping-native://auth?ticket={ticket}&state={state}")
    }

    fn jwt(exp: i64) -> String {
        // {"exp":…,"sid":"sess_1","sub":"user_1"}
        let claims = format!(r#"{{"exp":{exp},"sid":"sess_1","sub":"user_1"}}"#);
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut encoded = String::new();
        for chunk in claims.as_bytes().chunks(3) {
            let value = chunk
                .iter()
                .fold(0_u32, |acc, byte| (acc << 8) | u32::from(*byte))
                << (8 * (3 - chunk.len()));
            for index in 0..(chunk.len() + 1) {
                encoded.push(alphabet[((value >> (18 - index * 6)) & 63) as usize] as char);
            }
        }
        format!("e30.{encoded}.sig")
    }

    #[test]
    fn state_and_callback_match_the_web_contract_with_the_new_scheme() {
        assert!(is_state(STATE));
        assert!(!is_state(&STATE.to_uppercase()));
        assert!(is_ticket(TICKET));
        assert_eq!(
            browser_url("https://classping.space/anything", STATE).unwrap(),
            format!("https://classping.space/desktop-auth?state={STATE}&client=native")
        );
        assert_eq!(
            parse_callback(&callback(TICKET, STATE)).unwrap(),
            Callback {
                ticket: TICKET.into(),
                state: STATE.into()
            }
        );
        assert_eq!(
            parse_callback(&callback("bad%20ticket", STATE)),
            Err(Rejected::Malformed)
        );
        assert_eq!(
            parse_callback(&format!("{}&state={OTHER}", callback(TICKET, STATE))),
            Err(Rejected::Malformed)
        );
        assert_eq!(
            parse_callback(&callback(TICKET, STATE).replace("classping-native", "classping")),
            Err(Rejected::NotAuthLink)
        );
    }

    #[test]
    fn state_is_single_use_expires_and_mismatch_does_not_cancel_it() {
        let mut pending = PendingSignIn::default();
        pending.begin(STATE.into(), 1_000);
        assert_eq!(
            pending.accept(&callback("attacker", OTHER), 2_000),
            Err(Rejected::StateMismatch)
        );
        assert_eq!(
            pending.accept(&callback(TICKET, STATE), 2_000).as_deref(),
            Ok(TICKET)
        );
        assert_eq!(
            pending.accept(&callback(TICKET, STATE), 2_000),
            Err(Rejected::NoPendingSignIn)
        );
        pending.begin(STATE.into(), 1_000);
        assert_eq!(
            pending.accept(&callback(TICKET, STATE), 1_000 + STATE_TTL_MS + 1),
            Err(Rejected::Expired)
        );
    }

    #[test]
    fn random_state_is_256_bits_as_lowercase_hex() {
        let first = new_state().unwrap();
        let second = new_state().unwrap();
        assert!(is_state(&first));
        assert_ne!(first, second);
    }

    #[test]
    fn saved_credential_round_trips_without_a_session_jwt() {
        let credential = Credential {
            device_token: "device-token".into(),
            client_id: "client_1".into(),
            session_id: "sess_1".into(),
            account: Account {
                user_id: "user_1".into(),
                email: "student@example.com".into(),
                display_name: "Ada Student".into(),
            },
        };
        let secret = credential.to_secret();
        assert!(!secret.contains("sessionJwt"));
        assert_eq!(Credential::from_secret(&secret).unwrap(), credential);
    }

    #[test]
    fn jwt_validation_and_refresh_decision_use_exp_sub_and_sid() {
        let token = parse_session_token(&jwt(1_100)).unwrap();
        assert_eq!(token.user_id, "user_1");
        assert_eq!(token.session_id, "sess_1");
        assert!(!should_refresh(&token, 1_084));
        assert!(should_refresh(&token, 1_085));
        assert!(parse_session_token("not-a-jwt").is_err());
    }

    #[test]
    fn publishable_key_only_reveals_the_public_frontend_url() {
        // base64url("clerk.classping.space$")
        let key = "pk_live_Y2xlcmsuY2xhc3NwaW5nLnNwYWNlJA";
        assert_eq!(
            Config::from_publishable_key(key).unwrap().frontend_api,
            "https://clerk.classping.space"
        );
        assert!(Config::from_publishable_key("sk_live_secret").is_err());
    }

    #[test]
    fn ticket_exchange_and_refresh_follow_clerks_native_protocol() {
        let token = jwt(2_000_000_000);
        let sign_in = json!({
            "response": {"status": "complete", "created_session_id": "sess_1"},
            "client": {
                "id": "client_1",
                "sessions": [{
                    "id": "sess_1",
                    "status": "active",
                    "user": {
                        "id": "user_1",
                        "first_name": "Ada",
                        "last_name": "Student",
                        "primary_email_address_id": "email_1",
                        "email_addresses": [{"id": "email_1", "email_address": "ada@example.com"}]
                    }
                }]
            }
        });
        let server = MockServer::start(vec![
            Reply::json(200, &sign_in).header("Authorization", "device-one"),
            Reply::json(200, &json!({"jwt": token})).header("Authorization", "device-two"),
        ]);
        let client = ClerkClient::new(Config::from_frontend_api(&server.url()).unwrap());
        let credential = client.redeem_ticket(TICKET).unwrap();
        assert_eq!(credential.account.email, "ada@example.com");
        assert_eq!(credential.account.display_name, "Ada Student");
        let (refreshed, rotated) = client.refresh(&credential).unwrap();
        assert_eq!(refreshed.user_id, "user_1");
        assert_eq!(rotated, "device-two");
        let requests = server.requests();
        assert_eq!(requests[0].line, "POST /v1/client/sign_ins HTTP/1.1");
        assert!(requests[0].body.contains("strategy=ticket"));
        assert_eq!(
            requests[1].line,
            "POST /v1/client/sessions/sess_1/tokens HTTP/1.1"
        );
        assert_eq!(requests[1].header("Authorization").as_deref(), Some("device-one"));
        assert_eq!(
            requests[1].header("x-clerk-client-id").as_deref(),
            Some("client_1")
        );
    }

    #[test]
    fn a_nameless_account_borrows_its_linked_google_name() {
        let user = json!({"external_accounts": [
            {"provider": "oauth_github", "first_name": "Not", "last_name": "This"},
            {"provider": "oauth_google", "first_name": "Ada", "last_name": "Student"}
        ]});
        assert_eq!(linked_google_name(user.as_object().unwrap()), "Ada Student");
        assert_eq!(linked_google_name(&Map::new()), "");
    }

    #[test]
    fn exchange_refuses_incomplete_or_cross_account_responses() {
        let server = MockServer::start(vec![
            Reply::json(
                200,
                &json!({"response": {"status": "needs_second_factor"}, "client": {}}),
            )
            .header("Authorization", "device"),
        ]);
        let client = ClerkClient::new(Config::from_frontend_api(&server.url()).unwrap());
        assert!(client.redeem_ticket(TICKET).is_err());
    }
}

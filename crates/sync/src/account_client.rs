//! The web's account routes: email preferences, feedback, photo, deletion.
//!
//! Web contract: `app/api/email/prefs`, `/feedback`, `/avatar` and
//! `/account`. The desktop sends the student's short-lived Clerk session as a
//! bearer token, the same as the import routes; what the answers mean is in
//! `domain::web_account`.

use std::time::Duration;

use classping_domain::web_account::Reply;
use serde_json::Value;

use crate::client::SyncError;

const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

pub struct AccountClient {
    base: String,
    agent: ureq::Agent,
}

impl AccountClient {
    pub fn new(base: &str) -> Result<Self, SyncError> {
        let parsed =
            url::Url::parse(base.trim()).map_err(|_| SyncError::Config("Invalid ClassPing URL".into()))?;
        let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
        if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
            return Err(SyncError::Config("The ClassPing URL must use https".into()));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            // A redirect means "sign in" here; following it would also carry
            // the session to another page.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build()
            .into();
        Ok(Self {
            base: base.trim().trim_end_matches('/').into(),
            agent,
        })
    }

    /// One request. No answer at all is `status: 0`, never an error: every
    /// caller has words for it.
    pub fn send(&self, method: &str, path: &str, token: &str, body: Option<&Value>) -> Reply {
        let url = format!("{}{path}", self.base);
        let bearer = format!("Bearer {token}");
        let text = body.map(Value::to_string);
        let sent = match method {
            "GET" => self.agent.get(&url).header("Authorization", &bearer).call(),
            "DELETE" => self.agent.delete(&url).header("Authorization", &bearer).call(),
            _ => {
                let request = if method == "PUT" {
                    self.agent.put(&url)
                } else {
                    self.agent.post(&url)
                };
                request
                    .header("Authorization", &bearer)
                    .header("Content-Type", "application/json")
                    .send(text.as_deref().unwrap_or("{}"))
            }
        };
        let Ok(mut response) = sent else {
            return Reply::default();
        };
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or(Value::Null);
        Reply { status, body }
    }

    /// Send, and once more with a fresh session if the first was refused.
    /// `token(force)` mints or reuses the session token.
    pub fn send_signed(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        token: impl Fn(bool) -> Result<String, SyncError>,
    ) -> Reply {
        let attempt = |force| match token(force) {
            Ok(t) => self.send(method, path, &t, body),
            Err(SyncError::Network(_)) => Reply::default(),
            Err(_) => Reply {
                status: 401,
                body: Value::Null,
            },
        };
        let first = attempt(false);
        if first.token_refused() {
            attempt(true)
        } else {
            first
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockServer, Reply as Mock};
    use serde_json::json;

    fn token(force: bool) -> Result<String, SyncError> {
        Ok(if force { "fresh" } else { "cached" }.into())
    }

    #[test]
    fn sends_the_session_and_reads_the_answer() {
        let server = MockServer::start(vec![Mock::json(200, &json!({"weekly": true}))]);
        let c = AccountClient::new(&server.url()).unwrap();
        let reply = c.send_signed("PUT", "/api/email/prefs", Some(&json!({"weekly": false})), token);
        assert_eq!((reply.status, reply.body["weekly"].as_bool()), (200, Some(true)));
        let seen = server.requests();
        assert!(seen[0].line.starts_with("PUT /api/email/prefs "));
        assert_eq!(seen[0].header("Authorization").as_deref(), Some("Bearer cached"));
        assert_eq!(
            serde_json::from_str::<Value>(&seen[0].body).unwrap()["weekly"],
            false
        );
    }

    #[test]
    fn a_refused_session_is_refreshed_once() {
        let server = MockServer::start(vec![Mock::empty(401), Mock::json(200, &json!({"ok": true}))]);
        let c = AccountClient::new(&server.url()).unwrap();
        assert!(c.send_signed("DELETE", "/api/account", None, token).ok());
        let seen = server.requests();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].header("Authorization").as_deref(), Some("Bearer fresh"));
    }

    #[test]
    fn a_redirect_is_not_followed_and_no_answer_is_zero() {
        let server = MockServer::start(vec![
            Mock::empty(302).header("Location", "https://evil.example/"),
            Mock::empty(302).header("Location", "https://evil.example/"),
        ]);
        let c = AccountClient::new(&server.url()).unwrap();
        assert!(
            c.send_signed("GET", "/api/email/prefs", None, token)
                .token_refused()
        );
        let c = AccountClient::new("http://127.0.0.1:9").unwrap();
        assert_eq!(c.send("GET", "/x", "t", None).status, 0);
        assert!(
            AccountClient::new("http://classping.space").is_err(),
            "https only"
        );
    }
}

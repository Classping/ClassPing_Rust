//! Authenticated client for the web's existing import routes.
//!
//! Web contract: `app/api/import/ics`, `/classroom`, and `/schedule`. The
//! desktop sends the signed-in student's short-lived Clerk session JWT. No
//! server key, Google token, or OpenAI key enters the app.

use std::time::Duration;

use classping_domain::imports::{ImportResult, import_result_from_json};
use serde_json::{Value, json};

use crate::client::SyncError;

const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(90);

pub struct ImportClient {
    base: String,
    agent: ureq::Agent,
}

impl ImportClient {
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
            .build()
            .into();
        Ok(Self {
            base: base.trim().trim_end_matches('/').into(),
            agent,
        })
    }

    fn post(&self, path: &str, token: &str, body: &Value) -> Result<Value, SyncError> {
        let body = body.to_string();
        let response = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(body.as_str())
            .map_err(|error| SyncError::Network(error.to_string()))?;
        Self::finish(response)
    }

    fn finish(mut response: ureq::http::Response<ureq::Body>) -> Result<Value, SyncError> {
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|error| SyncError::BadResponse(error.to_string()))?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|_| SyncError::BadResponse("The import server returned invalid JSON".into()))?;
        if (200..300).contains(&status) {
            return Ok(value);
        }
        let message = value
            .get("message")
            .or_else(|| value.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("The import server rejected the request")
            .to_owned();
        Err(SyncError::Http { status, message })
    }

    pub fn calendar(&self, token: &str, url: &str) -> Result<ImportResult, SyncError> {
        let value = self.post("/api/import/ics", token, &json!({ "url": url }))?;
        import_result_from_json(&value).map_err(SyncError::BadResponse)
    }

    pub fn classroom(&self, token: &str, time_zone: &str) -> Result<(ImportResult, Value), SyncError> {
        let value = self.post("/api/import/classroom", token, &json!({ "timeZone": time_zone }))?;
        let result = import_result_from_json(&value).map_err(SyncError::BadResponse)?;
        let course_of = value.get("courseOf").cloned().unwrap_or_else(|| json!({}));
        Ok((result, course_of))
    }

    /// The schedule route owns OCR/AI and its explicit consent envelope. The
    /// UI can add image selection later without changing this security edge.
    pub fn schedule(&self, token: &str, images: &[Value], consent: &str) -> Result<Value, SyncError> {
        self.post(
            "/api/import/schedule",
            token,
            &json!({ "images": images, "consent": consent }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockServer, Reply};

    #[test]
    fn calendar_calls_the_existing_route_with_the_session() {
        let server = MockServer::start(vec![Reply::json(
            200,
            &json!({
                "classes": [{
                    "name":"Physics", "short":"Physi", "color":"indigo",
                    "days":[0], "start":540, "end":600, "remindBefore":15,
                    "alarm":true, "sourceUid":"lecture"
                }],
                "tasks":[], "skipped":0, "cancelled":[]
            }),
        )]);
        let result = ImportClient::new(&server.url())
            .unwrap()
            .calendar("session-jwt", "https://canvas.edu/feed.ics")
            .unwrap();
        assert_eq!(result.classes[0].name, "Physics");
        let seen = server.requests();
        assert!(seen[0].line.starts_with("POST /api/import/ics "));
        assert_eq!(
            seen[0].header("Authorization").as_deref(),
            Some("Bearer session-jwt")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&seen[0].body).unwrap()["url"],
            "https://canvas.edu/feed.ics"
        );
    }

    #[test]
    fn errors_keep_the_servers_student_facing_message() {
        let server = MockServer::start(vec![Reply::json(
            400,
            &json!({"error":"blocked_url","message":"That link points somewhere we can't fetch."}),
        )]);
        let error = ImportClient::new(&server.url())
            .unwrap()
            .calendar("session-jwt", "http://127.0.0.1/a")
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("That link points somewhere we can't fetch.")
        );
    }
}

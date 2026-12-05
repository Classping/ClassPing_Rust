//! The Supabase REST (PostgREST) client: read a table, upsert changed rows,
//! purge rows. Phase 3b.
//!
//! What it promises:
//! - **Only the public key.** The project URL and its publishable (anon)
//!   key, plus the signed-in user's JWT; Row Level Security on the server
//!   decides what that user may touch. A secret or service-role key is
//!   refused at construction ([`Config::new`]), so one can't ship by mistake.
//! - **Scoped writes.** Every upsert batch goes through
//!   [`columns::scope_rows`], so it names exactly the columns this client
//!   owns and never nulls a column a newer client set.
//! - **Bounded reads.** Pages of [`PAGE_ROWS`] (Supabase caps a response at
//!   1000 rows by default, so an unpaged read could silently truncate a big
//!   planner), each at most [`MAX_RESPONSE_BYTES`], with timeouts.
//! - **Honest errors.** Failures carry text that `describe_sync_error` and
//!   `is_auth_error` understand ("401", "JWT", "network").

use std::time::Duration;

use serde_json::Value;

use crate::columns::{self, ColumnError, column_list, scope_rows};
use crate::map::Obj;
use crate::row::Row;

/// Rows per page of a read.
pub const PAGE_ROWS: usize = 500;
/// The largest single response body accepted.
pub const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
/// Ids per purge request, keeping the URL well under server limits.
pub const PURGE_BATCH: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("network error: {0}")]
    Network(String),
    #[error("HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("unexpected response: {0}")]
    BadResponse(String),
    #[error(transparent)]
    Columns(#[from] ColumnError),
    #[error("{0}")]
    Config(String),
    #[error("{count} concurrent change(s) in {table} need review")]
    Conflict { table: &'static str, count: usize },
    #[error("{count} server row(s) could not be read safely")]
    UnreadableRows { count: usize },
    /// Clerk refused to mint a token: the session ended (expired, revoked or
    /// signed out elsewhere). No retry can fix it; only signing in again.
    #[error("signed out: {0}")]
    SignedOut(String),
}

impl SyncError {
    /// Whether a fresh token could fix this (`isAuthError` on our text).
    /// Not for `SignedOut`: Clerk already refused, and asking again won't help.
    pub fn is_auth(&self) -> bool {
        !matches!(self, Self::SignedOut(_)) && crate::is_auth_error(&self.to_string())
    }

    /// What to tell the student (`describeSyncError`).
    pub fn describe(&self) -> String {
        match self {
            Self::Conflict { .. } => {
                "Changes on this device and another device need review. Your local work is still saved."
                    .into()
            }
            Self::UnreadableRows { .. } => {
                "Some cloud data could not be read. Your local work is still saved.".into()
            }
            Self::SignedOut(_) => "Sign in again to sync. Your changes are saved on this device.".into(),
            _ => crate::describe_sync_error(&self.to_string()),
        }
    }
}

/// Where the planner lives: the project URL and its publishable key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    base: String,
    anon_key: String,
}

impl Config {
    /// Refuses anything but an https project URL (plain http only for a
    /// local test server) and anything that looks like a secret key.
    pub fn new(url: &str, anon_key: &str) -> Result<Self, SyncError> {
        let parsed =
            url::Url::parse(url.trim()).map_err(|_| SyncError::Config("Invalid Supabase URL".into()))?;
        let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
        if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
            return Err(SyncError::Config("The Supabase URL must use https".into()));
        }
        if is_secret_key(anon_key) {
            return Err(SyncError::Config(
                "Refusing a secret or service-role key: the app may only hold the publishable key".into(),
            ));
        }
        Ok(Self {
            base: url.trim().trim_end_matches('/').to_owned(),
            anon_key: anon_key.trim().to_owned(),
        })
    }
}

/// A Supabase secret key (`sb_secret_…`) or a legacy JWT whose role is
/// `service_role`. Either would bypass Row Level Security.
pub fn is_secret_key(key: &str) -> bool {
    let key = key.trim();
    if key.starts_with("sb_secret_") {
        return true;
    }
    // Legacy keys are JWTs: look at the payload's role claim.
    key.split('.')
        .nth(1)
        .and_then(base64url_decode)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|claims| claims.get("role").and_then(Value::as_str) == Some("service_role"))
}

fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Percent-encode a query value (RFC 3986 unreserved characters kept).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The conflict target for a table's upserts.
fn conflict_key(table: &str) -> &'static str {
    match table {
        "profiles" | "game_state" => "user_id",
        _ => "id",
    }
}

pub struct Client {
    config: Config,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(config: Config) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Self { config, agent }
    }

    fn url(&self, table: &str, query: &str) -> String {
        format!("{}/rest/v1/{table}?{query}", self.config.base)
    }

    fn check_table(table: &str) -> Result<(), SyncError> {
        columns::table_columns(table)
            .map(|_| ())
            .ok_or_else(|| ColumnError::UnknownTable(table.into()).into())
    }

    /// Turn a response into its body, or the error it describes.
    fn finish(mut resp: ureq::http::Response<ureq::Body>) -> Result<String, SyncError> {
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|e| SyncError::BadResponse(e.to_string()))?;
        if (200..300).contains(&status) {
            return Ok(body);
        }
        // PostgREST errors are JSON with a `message`; keep it for wording.
        let message = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| body.chars().take(200).collect());
        Err(SyncError::Http { status, message })
    }

    fn network(e: &ureq::Error) -> SyncError {
        SyncError::Network(e.to_string())
    }

    /// Every row of `table` this user may see, page by page, in id order so
    /// pages never overlap or skip.
    pub fn select_all(&self, table: &str, token: &str) -> Result<Vec<Obj>, SyncError> {
        Self::check_table(table)?;
        let order = conflict_key(table);
        let mut out = Vec::new();
        loop {
            let query = format!(
                "select=*&order={order}.asc&limit={PAGE_ROWS}&offset={}",
                out.len()
            );
            let resp = self
                .agent
                .get(&self.url(table, &query))
                .header("apikey", &self.config.anon_key)
                .header("Authorization", &format!("Bearer {token}"))
                .header("Accept", "application/json")
                .call()
                .map_err(|e| Self::network(&e))?;
            let body = Self::finish(resp)?;
            let page: Vec<Value> =
                serde_json::from_str(&body).map_err(|e| SyncError::BadResponse(e.to_string()))?;
            let n = page.len();
            out.extend(page.into_iter().filter_map(|v| match v {
                Value::Object(o) => Some(o),
                _ => None,
            }));
            if n < PAGE_ROWS {
                return Ok(out);
            }
        }
    }

    /// Upsert a batch, scoped to the columns this client owns. An empty
    /// batch sends nothing.
    pub fn upsert(&self, table: &str, rows: &[Row], token: &str) -> Result<(), SyncError> {
        let scoped = scope_rows(table, rows)?;
        if scoped.is_empty() {
            return Ok(());
        }
        let query = format!(
            "on_conflict={}&columns={}",
            conflict_key(table),
            encode(&column_list(&scoped))
        );
        let body = format!(
            "[{}]",
            scoped.iter().map(Row::to_json).collect::<Vec<_>>().join(",")
        );
        let resp = self
            .agent
            .post(&self.url(table, &query))
            .header("apikey", &self.config.anon_key)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .header("Prefer", "resolution=merge-duplicates,return=minimal")
            .send(body.as_str())
            .map_err(|e| Self::network(&e))?;
        Self::finish(resp).map(|_| ())
    }

    /// Delete rows for good (a purge from Recently Deleted), in batches.
    pub fn purge(&self, table: &str, ids: &[String], token: &str) -> Result<(), SyncError> {
        Self::check_table(table)?;
        for chunk in ids.chunks(PURGE_BATCH) {
            let list = chunk
                .iter()
                .map(|id| format!("\"{}\"", id.replace('\\', "\\\\").replace('"', "\\\"")))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!("id=in.{}", encode(&format!("({list})")));
            let resp = self
                .agent
                .delete(&self.url(table, &query))
                .header("apikey", &self.config.anon_key)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| Self::network(&e))?;
            Self::finish(resp)?;
        }
        Ok(())
    }

    /// The device timezone, written on its own: two columns, every other
    /// profile column untouched (the web's out-of-band `tz` upsert).
    pub fn set_timezone(&self, user_id: &str, tz: &str, token: &str) -> Result<(), SyncError> {
        let row = Row::new().col("user_id", user_id).col("tz", tz);
        let query = format!("on_conflict=user_id&columns={}", encode(&columns::TZ.join(",")));
        let resp = self
            .agent
            .post(&self.url("profiles", &query))
            .header("apikey", &self.config.anon_key)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .header("Prefer", "resolution=merge-duplicates,return=minimal")
            .send(format!("[{}]", row.to_json()).as_str())
            .map_err(|e| Self::network(&e))?;
        Self::finish(resp).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockServer, Reply};
    use serde_json::json;

    fn client(server: &MockServer) -> Client {
        Client::new(Config::new(&server.url(), "sb_publishable_test").unwrap())
    }

    #[test]
    fn refuses_secret_keys_and_plain_http() {
        assert!(Config::new("https://x.supabase.co", "sb_secret_abc").is_err());
        // A legacy service-role JWT: header.payload.signature.
        let payload = "eyJyb2xlIjoic2VydmljZV9yb2xlIn0"; // {"role":"service_role"}
        assert!(Config::new("https://x.supabase.co", &format!("eyJh.{payload}.sig")).is_err());
        let anon = "eyJyb2xlIjoiYW5vbiJ9"; // {"role":"anon"}
        assert!(Config::new("https://x.supabase.co", &format!("eyJh.{anon}.sig")).is_ok());
        assert!(Config::new("http://x.supabase.co", "sb_publishable_x").is_err());
        assert!(Config::new("http://127.0.0.1:9", "sb_publishable_x").is_ok());
        assert!(Config::new("not a url", "k").is_err());
    }

    #[test]
    fn reads_every_page_with_the_key_and_token() {
        let first: Vec<Value> = (0..PAGE_ROWS)
            .map(|i| json!({"id": format!("t{i:04}")}))
            .collect();
        let server = MockServer::start(vec![
            Reply::json(200, &Value::Array(first)),
            Reply::json(200, &json!([{"id": "t9999"}])),
        ]);
        let rows = client(&server).select_all("tasks", "jwt-1").unwrap();
        assert_eq!(rows.len(), PAGE_ROWS + 1);
        let seen = server.requests();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0]
                .line
                .starts_with("GET /rest/v1/tasks?select=*&order=id.asc&limit=500&offset=0 ")
        );
        assert!(seen[1].line.contains("offset=500"));
        assert_eq!(seen[0].header("apikey").as_deref(), Some("sb_publishable_test"));
        assert_eq!(seen[0].header("authorization").as_deref(), Some("Bearer jwt-1"));
    }

    #[test]
    fn upserts_a_scoped_batch_and_skips_an_empty_one() {
        let server = MockServer::start(vec![Reply::empty(201)]);
        let c = client(&server);
        c.upsert("tasks", &[], "jwt").unwrap();
        let rows = [
            Row::new()
                .col("id", "t1")
                .col("user_id", "u")
                .col("title", "A")
                .col("rev", 3),
            Row::new().col("id", "t2").col("user_id", "u").col("title", "B"),
        ];
        c.upsert("tasks", &rows, "jwt").unwrap();
        let seen = server.requests();
        assert_eq!(seen.len(), 1, "the empty batch sent nothing");
        assert!(
            seen[0]
                .line
                .starts_with("POST /rest/v1/tasks?on_conflict=id&columns=id%2Cuser_id%2Ctitle ")
        );
        assert_eq!(
            seen[0].header("prefer").as_deref(),
            Some("resolution=merge-duplicates,return=minimal")
        );
        assert_eq!(
            seen[0].body,
            r#"[{"id":"t1","user_id":"u","title":"A"},{"id":"t2","user_id":"u","title":"B"}]"#
        );
    }

    #[test]
    fn purges_in_quoted_batches() {
        let ids: Vec<String> = (0..PURGE_BATCH + 1).map(|i| format!("n{i}")).collect();
        let server = MockServer::start(vec![Reply::empty(204), Reply::empty(204)]);
        client(&server).purge("notes", &ids, "jwt").unwrap();
        let seen = server.requests();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0]
                .line
                .starts_with("DELETE /rest/v1/notes?id=in.%28%22n0%22%2C%22n1%22")
        );
        assert!(seen[1].line.contains("%22n100%22%29"));
    }

    #[test]
    fn errors_carry_wording_the_status_rules_understand() {
        let server = MockServer::start(vec![
            Reply::json(401, &json!({"message": "JWT expired"})),
            Reply::json(
                403,
                &json!({"message": "new row violates row-level security policy"}),
            ),
        ]);
        let c = client(&server);
        let e = c.select_all("classes", "old").unwrap_err();
        assert!(e.is_auth());
        assert_eq!(
            e.describe(),
            "Your session expired. Sign in again to keep syncing."
        );
        let e = c
            .upsert("classes", &[Row::new().col("id", "c").col("user_id", "u")], "t")
            .unwrap_err();
        assert!(!e.is_auth());
        assert!(e.describe().starts_with("This account isn't allowed"));
    }

    #[test]
    fn an_unreachable_server_is_a_network_error() {
        let c = Client::new(Config::new("http://127.0.0.1:9", "sb_publishable_x").unwrap());
        let e = c.select_all("tasks", "t").unwrap_err();
        assert!(matches!(e, SyncError::Network(_)));
        assert_eq!(e.describe(), "Couldn't reach the server.");
    }

    #[test]
    fn refuses_tables_it_does_not_own_and_oversized_bodies() {
        let server = MockServer::start(vec![Reply::raw(
            200,
            "x".repeat(MAX_RESPONSE_BYTES as usize + 10),
        )]);
        let c = client(&server);
        assert!(matches!(c.select_all("users", "t"), Err(SyncError::Columns(_))));
        assert!(matches!(
            c.select_all("tasks", "t"),
            Err(SyncError::BadResponse(_))
        ));
    }

    #[test]
    fn writes_the_timezone_alone() {
        let server = MockServer::start(vec![Reply::empty(201)]);
        client(&server)
            .set_timezone("u1", "America/Toronto", "jwt")
            .unwrap();
        let seen = server.requests();
        assert!(
            seen[0]
                .line
                .starts_with("POST /rest/v1/profiles?on_conflict=user_id&columns=user_id%2Ctz ")
        );
        assert_eq!(seen[0].body, r#"[{"user_id":"u1","tz":"America/Toronto"}]"#);
    }
}

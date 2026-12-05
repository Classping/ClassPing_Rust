//! Background sync coordinator for phase 3d.
//! Web contract: `lib/store.tsx`, `lib/sync.ts`, and `lib/supabase-sync.ts`.
//!
//! The merge and network rules live in `classping_sync`; this module moves
//! immutable planner snapshots onto a worker thread, persists every server
//! acknowledgement, and publishes only small status flags back to Slint.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use classping_domain::{ClassItem, GradeItem, Profile, TaskItem};
use classping_integrations::SecretStore;
use classping_storage::{Database, Kept, SyncSnapshot};
use classping_sync::auth::{ClerkClient, SessionToken};
use classping_sync::client::{Client, Config, SyncError};
use classping_sync::engine::{self, Ack, Planner, Remote, Signed, Snapshot};
use classping_sync::merge::TableSnapshot;
use serde_json::{Value, json};

use crate::auth;

#[derive(Debug)]
pub struct Runtime {
    generation: AtomicU64,
    pub running: AtomicBool,
    pub reload_needed: AtomicBool,
    pulled_for: Mutex<Option<String>>,
    status: Mutex<classping_sync::SyncStatus>,
    retry_at_ms: Mutex<i64>,
    attempt: Mutex<usize>,
    pull_after_push: AtomicBool,
    last_pull_at_ms: std::sync::atomic::AtomicI64,
}

const REFRESH_INTERVAL_MS: i64 = 60_000;

impl Default for Runtime {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(1),
            running: AtomicBool::new(false),
            reload_needed: AtomicBool::new(false),
            pulled_for: Mutex::new(None),
            status: Mutex::new(classping_sync::SyncStatus::Saved { pending: 0 }),
            retry_at_ms: Mutex::new(0),
            attempt: Mutex::new(0),
            pull_after_push: AtomicBool::new(false),
            last_pull_at_ms: std::sync::atomic::AtomicI64::new(0),
        }
    }
}

impl Runtime {
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        *self.pulled_for.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) =
            classping_sync::SyncStatus::Saved { pending: 0 };
        *self.retry_at_ms.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        *self.attempt.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        self.pull_after_push.store(false, Ordering::SeqCst);
        self.last_pull_at_ms.store(0, Ordering::SeqCst);
    }

    pub fn status(&self) -> classping_sync::SyncStatus {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_status(&self, status: classping_sync::SyncStatus) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }

    pub fn is_pulled_for(&self, account: &str) -> bool {
        self.pulled_for
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            == Some(account)
    }

    pub fn should_wait(&self, now_ms: i64) -> bool {
        now_ms < *self.retry_at_ms.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn local_changed_during_pull(&self, pending: usize) {
        self.reload_needed.store(true, Ordering::SeqCst);
        self.set_status(classping_sync::SyncStatus::Saved { pending });
    }

    pub fn try_start(&self) -> bool {
        self.running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn needs_pull(&self, account: &str, now_ms: i64) -> bool {
        !self.is_pulled_for(account)
            || self.pull_after_push.load(Ordering::SeqCst)
            || now_ms.saturating_sub(self.last_pull_at_ms.load(Ordering::SeqCst)) >= REFRESH_INTERVAL_MS
    }

    fn succeeded_pull(&self, account: &str, now_ms: i64) {
        *self.pulled_for.lock().unwrap_or_else(|e| e.into_inner()) = Some(account.into());
        self.pull_after_push.store(false, Ordering::SeqCst);
        self.last_pull_at_ms.store(now_ms, Ordering::SeqCst);
        self.succeeded();
    }

    fn succeeded(&self) {
        *self.retry_at_ms.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        *self.attempt.lock().unwrap_or_else(|e| e.into_inner()) = 0;
    }

    fn failed(&self, error: &SyncError, now_ms: i64, pending: usize) {
        let mut attempt = self.attempt.lock().unwrap_or_else(|e| e.into_inner());
        let delay = classping_sync::retry_delay(*attempt) as i64;
        *attempt += 1;
        *self.retry_at_ms.lock().unwrap_or_else(|e| e.into_inner()) = now_ms.saturating_add(delay);
        self.set_status(if matches!(error, SyncError::Network(_)) {
            classping_sync::SyncStatus::Offline { pending }
        } else {
            classping_sync::SyncStatus::Error {
                message: Some(error.describe()),
            }
        });
    }
}

/// The project URL and anon key, both public. Release builds get them at
/// compile time from CI (an app opened from Applications or the Start menu
/// has no environment); a development run may override them.
pub fn supabase_config() -> Result<Config, String> {
    let value = |name: &str, built_in: Option<&'static str>| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| built_in.filter(|v| !v.trim().is_empty()).map(str::to_owned))
            .ok_or_else(|| format!("{name} isn't configured in this build"))
    };
    Config::new(
        &value("CLASSPING_SUPABASE_URL", option_env!("CLASSPING_SUPABASE_URL"))?,
        &value(
            "CLASSPING_SUPABASE_ANON_KEY",
            option_env!("CLASSPING_SUPABASE_ANON_KEY"),
        )?,
    )
    .map_err(|error| error.to_string())
}

pub fn planner(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    grades: &[GradeItem],
    notes: &[classping_domain::notes::Note],
    sessions: &[classping_domain::study::StudySession],
    profile: &Profile,
    kept: Kept,
) -> (Planner, Kept) {
    let plans = kept
        .get("taskPlans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(classping_sync::planner::WebItem::from_value)
        .collect();
    let progress = ["trophies", "xp", "pet", "boss"]
        .into_iter()
        .filter_map(|key| kept.get(key).cloned().map(|value| (key.into(), value)))
        .collect();
    (
        Planner {
            classes: classes.to_vec(),
            tasks: tasks.to_vec(),
            grades: grades.to_vec(),
            notes: notes.to_vec(),
            plans,
            sessions: sessions.to_vec(),
            profile: profile.clone(),
            progress,
        },
        kept,
    )
}

pub fn from_storage(snapshot: SyncSnapshot) -> Snapshot {
    Snapshot {
        tables: snapshot
            .tables
            .into_iter()
            .map(|(table, rows)| (table, rows.into_iter().collect::<TableSnapshot>()))
            .collect(),
        profile: snapshot.profile,
        game: snapshot.game,
    }
}

pub fn to_storage(snapshot: &Snapshot, last_synced_at: Option<i64>) -> SyncSnapshot {
    SyncSnapshot {
        tables: snapshot.tables.clone(),
        profile: snapshot.profile.clone(),
        game: snapshot.game.clone(),
        last_synced_at,
    }
}

fn snapshot_for_restore(planner: &Planner, mut kept: Kept) -> classping_storage::Snapshot {
    kept.insert("notes".into(), json!(planner.notes));
    kept.insert("grades".into(), json!(planner.grades));
    kept.insert("studySessions".into(), json!(planner.sessions));
    kept.insert(
        "taskPlans".into(),
        Value::Array(
            planner
                .plans
                .iter()
                .map(|plan| Value::Object(plan.data.clone()))
                .collect(),
        ),
    );
    for key in ["trophies", "xp", "pet", "boss"] {
        match planner.progress.get(key) {
            Some(value) => {
                kept.insert(key.into(), value.clone());
            }
            None => {
                kept.remove(key);
            }
        }
    }
    classping_storage::Snapshot {
        classes: planner.classes.clone(),
        tasks: planner.tasks.clone(),
        profile: Some(planner.profile.clone()),
        kept,
    }
}

struct Guarded<'a> {
    remote: Signed<'a>,
    runtime: Arc<Runtime>,
    generation: u64,
}

impl Guarded<'_> {
    fn active(&self) -> Result<(), SyncError> {
        (self.runtime.generation() == self.generation)
            .then_some(())
            .ok_or_else(|| SyncError::Network("sync cancelled".into()))
    }
}

impl Remote for Guarded<'_> {
    fn select_all(&self, table: &str) -> Result<Vec<classping_sync::map::Obj>, SyncError> {
        self.active()?;
        self.remote.select_all(table)
    }

    fn upsert(&self, table: &str, rows: &[classping_sync::row::Row]) -> Result<(), SyncError> {
        self.active()?;
        self.remote.upsert(table, rows)
    }

    fn purge(&self, table: &str, ids: &[String]) -> Result<(), SyncError> {
        self.active()?;
        self.remote.purge(table, ids)
    }
}

pub fn session_token(
    auth_state: &Arc<Mutex<auth::State>>,
    secrets: &Arc<dyn SecretStore>,
    now_seconds: i64,
    force: bool,
) -> Result<SessionToken, SyncError> {
    let (credential, cached) = {
        let auth = auth_state.lock().unwrap_or_else(|e| e.into_inner());
        (
            auth.credential
                .clone()
                .ok_or_else(|| SyncError::Config("signed out".into()))?,
            auth.token.clone(),
        )
    };
    if !force
        && let Some(cached) = cached
        && !classping_sync::auth::should_refresh(&cached, now_seconds)
    {
        return Ok(cached);
    }
    let clerk = ClerkClient::new(auth::clerk_config().map_err(SyncError::Config)?);
    let (fresh, rotated) = clerk.refresh(&credential).map_err(|error| {
        let error = classping_sync::auth::refresh_failure(error);
        if matches!(error, SyncError::SignedOut(_)) {
            mark_expired(auth_state, &credential.account.user_id);
        }
        error
    })?;
    let mut next = credential;
    next.device_token = rotated;
    secrets
        .set(auth::SECRET_KEY, &next.to_secret())
        .map_err(SyncError::Config)?;
    let mut auth = auth_state.lock().unwrap_or_else(|e| e.into_inner());
    if auth.credential.as_ref().map(|c| &c.account.user_id) == Some(&next.account.user_id) {
        auth.credential = Some(next);
        auth.token = Some(fresh.clone());
    }
    Ok(fresh)
}

/// Stop syncing this account until the student signs in again. Only the
/// account that was refused: a sign-in that raced this refresh is left alone.
fn mark_expired(auth_state: &Arc<Mutex<auth::State>>, user_id: &str) {
    let mut auth = auth_state.lock().unwrap_or_else(|e| e.into_inner());
    if auth.credential.as_ref().map(|c| c.account.user_id.as_str()) == Some(user_id) {
        auth.expired = true;
        auth.token = None;
    }
}

fn client() -> Result<Client, SyncError> {
    Ok(Client::new(supabase_config().map_err(SyncError::Config)?))
}

#[allow(clippy::too_many_arguments)]
pub fn pull(
    runtime: Arc<Runtime>,
    generation: u64,
    db_path: &Path,
    account: &str,
    planner: Planner,
    kept: Kept,
    include_lists: bool,
    expected_version: i64,
    auth_state: Arc<Mutex<auth::State>>,
    secrets: Arc<dyn SecretStore>,
    now_ms: i64,
) {
    runtime.set_status(classping_sync::SyncStatus::Syncing);
    let mut waiting = 0;
    let result = (|| {
        let mut db = Database::open(db_path).map_err(|error| SyncError::Config(error.to_string()))?;
        let snapshot = from_storage(
            db.sync_snapshot(account)
                .map_err(|error| SyncError::Config(error.to_string()))?,
        );
        waiting = engine::pending_count_scoped(&planner, &snapshot, account, include_lists);
        let sb = client()?;
        let run = |force| -> Result<engine::Pulled, SyncError> {
            let jwt = session_token(&auth_state, &secrets, now_ms / 1_000, force)?;
            let signed = Signed {
                client: &sb,
                token: &jwt.jwt,
            };
            let guarded = Guarded {
                remote: signed,
                runtime: Arc::clone(&runtime),
                generation,
            };
            engine::pull_scoped(
                &guarded,
                account,
                &planner,
                &snapshot,
                include_lists,
                || uuid::Uuid::new_v4().to_string(),
                now_ms,
            )
        };
        let pulled = match run(false) {
            Err(error) if error.is_auth() => run(true),
            other => other,
        }?;
        if runtime.generation() != generation {
            return Err(SyncError::Network("sync cancelled".into()));
        }
        let applied = db
            .apply_pulled(
                account,
                expected_version,
                &snapshot_for_restore(&pulled.planner, kept),
                &to_storage(&pulled.snapshot, Some(now_ms)),
                now_ms,
            )
            .map_err(|error| SyncError::Config(error.to_string()))?;
        Ok::<_, SyncError>(applied.then_some(pulled))
    })();
    match result {
        Ok(Some(pulled)) => {
            runtime.succeeded_pull(account, now_ms);
            runtime.reload_needed.store(true, Ordering::SeqCst);
            runtime.set_status(
                if engine::pending_count_scoped(&pulled.planner, &pulled.snapshot, account, include_lists)
                    == 0
                {
                    classping_sync::SyncStatus::Synced
                } else {
                    classping_sync::SyncStatus::Syncing
                },
            );
        }
        Ok(None) => runtime.local_changed_during_pull(waiting),
        Err(error) if runtime.generation() == generation => runtime.failed(&error, now_ms, waiting),
        Err(_) => {}
    }
    if runtime.generation() == generation {
        runtime.running.store(false, Ordering::SeqCst);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn push(
    runtime: Arc<Runtime>,
    generation: u64,
    db_path: &Path,
    account: &str,
    planner: Planner,
    include_lists: bool,
    auth_state: Arc<Mutex<auth::State>>,
    secrets: Arc<dyn SecretStore>,
    now_ms: i64,
) {
    runtime.set_status(classping_sync::SyncStatus::Syncing);
    let mut waiting = 0;
    let result = (|| {
        let mut db = Database::open(db_path).map_err(|error| SyncError::Config(error.to_string()))?;
        let mut snapshot = from_storage(
            db.sync_snapshot(account)
                .map_err(|error| SyncError::Config(error.to_string()))?,
        );
        waiting = engine::pending_count_scoped(&planner, &snapshot, account, include_lists);
        let sb = client()?;
        let mut run = |force: bool, snapshot: &mut Snapshot| -> Result<usize, SyncError> {
            let jwt = session_token(&auth_state, &secrets, now_ms / 1_000, force)?;
            let signed = Signed {
                client: &sb,
                token: &jwt.jwt,
            };
            let guarded = Guarded {
                remote: signed,
                runtime: Arc::clone(&runtime),
                generation,
            };
            engine::push_scoped(
                &guarded,
                account,
                &planner,
                snapshot,
                include_lists,
                |ack, acknowledged| persist_ack(&mut db, account, acknowledged, ack, now_ms),
            )
        };
        match run(false, &mut snapshot) {
            Err(error) if error.is_auth() => run(true, &mut snapshot),
            other => other,
        }
    })();
    match result {
        Ok(_) => {
            runtime.succeeded();
            // The web flushes then hydrates. Pulling after a successful push
            // catches another device's edits without risking an early push.
            runtime.pull_after_push.store(true, Ordering::SeqCst);
            runtime.set_status(classping_sync::SyncStatus::Syncing);
        }
        Err(error) if runtime.generation() == generation => runtime.failed(&error, now_ms, waiting),
        Err(_) => {}
    }
    if runtime.generation() == generation {
        runtime.running.store(false, Ordering::SeqCst);
    }
}

fn persist_ack(
    db: &mut Database,
    account: &str,
    snapshot: &Snapshot,
    ack: &Ack,
    now_ms: i64,
) -> Result<(), SyncError> {
    let result = match ack {
        Ack::Profile(_) | Ack::Game(_) => db.save_sync_state(account, &to_storage(snapshot, Some(now_ms))),
        Ack::Table { table, plan } => db.acknowledge_push(account, table, &plan.upserts, &plan.purges),
    };
    result.map_err(|error| SyncError::Config(format!("could not save the sync acknowledgement: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planner_reads_lists_and_kept_documents_without_losing_opaque_data() {
        let kept = Kept::from([
            ("taskPlans".into(), json!([{"id":"p1","taskId":"t1"}])),
            ("xp".into(), json!({"total": 5})),
            ("futureThing".into(), json!({"keep": true})),
        ]);
        let (planner, original) = planner(&[], &[], &[], &[], &[], &Profile::default(), kept);
        assert_eq!(planner.plans[0].id, "p1");
        assert_eq!(planner.progress["xp"], json!({"total": 5}));
        assert_eq!(original["futureThing"], json!({"keep": true}));
    }

    #[test]
    fn snapshots_keep_each_table_and_singleton() {
        let storage = SyncSnapshot {
            tables: [("tasks".into(), [("t1".into(), "h".into())].into())].into(),
            profile: Some("p".into()),
            game: Some("g".into()),
            last_synced_at: Some(5),
        };
        let engine = from_storage(storage.clone());
        assert_eq!(to_storage(&engine, storage.last_synced_at), storage);
    }

    #[test]
    fn a_signed_in_idle_planner_refreshes_periodically() {
        let runtime = Runtime::default();
        assert!(runtime.needs_pull("account", 100));
        runtime.succeeded_pull("account", 100);
        assert!(!runtime.needs_pull("account", 100 + REFRESH_INTERVAL_MS - 1));
        assert!(runtime.needs_pull("account", 100 + REFRESH_INTERVAL_MS));
        assert!(runtime.needs_pull("another-account", 101));
        runtime.reset();
        assert!(runtime.needs_pull("account", 102));
    }
}

//! Each provider's own model list, refreshed every six hours and saved.
//!
//! The dashboard used to ask every account for its models whenever a picker
//! opened. One available account now answers for its provider, the reply is saved
//! in the shared database, and pickers and `/v1/models` read the saved copy.
//!
//! A failed fetch never replaces a saved list. The next attempt waits half an
//! hour and starts from the account after the one that failed.

mod codebuddy;
mod discovery;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use router_db::Db;
use router_db::repos::connections::get_provider_connections;
use router_db::repos::provider_catalogs::{
    list_catalog_providers, read_provider_catalogs, save_provider_catalog,
};
use router_db::time::now_ms;
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};

pub use discovery::{
    Discovery, DiscoveryError, discover, merge_static_models, static_provider_models,
    supports_live_catalog,
};

use crate::executors::oauth::parse_time_ms;
use crate::services::account_fallback::get_earliest_model_lock_until;

const SYNC_INTERVAL_MS: i64 = 6 * 60 * 60 * 1000;
const SCAN_INTERVAL: Duration = Duration::from_secs(60);
const RETRY_DELAY_MS: i64 = 30 * 60 * 1000;
/// With no usable account there was no request to back off from.
const UNAVAILABLE_DELAY_MS: i64 = 60 * 1000;
const MAX_CONCURRENT_SYNCS: usize = 4;

/// The models to show, and how they were obtained.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProviderModels {
    pub models: Vec<Value>,
    pub synced_at: Option<i64>,
    /// Why this is not a fresh list, in words for the dashboard.
    pub warning: Option<String>,
    /// Set when there is nothing to show and the provider answered an error.
    pub error: Option<DiscoveryError>,
}

impl ProviderModels {
    fn saved(entry: &Value) -> Self {
        Self {
            models: entry["models"].as_array().cloned().unwrap_or_default(),
            synced_at: entry["syncedAt"].as_i64(),
            ..Self::default()
        }
    }

    fn warning(text: &str) -> Self {
        Self {
            warning: Some(text.to_string()),
            ..Self::default()
        }
    }
}

type Pending = Shared<BoxFuture<'static, ProviderModels>>;
type Discover =
    Arc<dyn Fn(Db, Value) -> BoxFuture<'static, Result<Discovery, DiscoveryError>> + Send + Sync>;

#[derive(Default)]
struct State {
    pending: HashMap<String, Pending>,
    retry_after: HashMap<String, i64>,
    last_failed: HashMap<String, String>,
}

/// Owns the fetches. One per process, shared by the scheduler and the routes.
pub struct ProviderModelSync {
    db: Db,
    discover: Discover,
    state: Mutex<State>,
    slots: Semaphore,
    wake: Notify,
}

impl ProviderModelSync {
    pub fn new(db: Db) -> Self {
        Self::with_discover(db, Arc::new(|db, conn| discover(db, conn).boxed()))
    }

    fn with_discover(db: Db, discover: Discover) -> Self {
        Self {
            db,
            discover,
            state: Mutex::default(),
            slots: Semaphore::new(MAX_CONCURRENT_SYNCS),
            wake: Notify::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Scan every minute, and right after [`Self::connections_changed`].
    pub fn start(self: &Arc<Self>) {
        self.restore_codebuddy();
        let sync = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                sync.scan();
                tokio::select! {
                    () = tokio::time::sleep(SCAN_INTERVAL) => {}
                    () = sync.wake.notified() => {}
                }
            }
        });
    }

    /// A connection was added, repointed or activated. Whatever made the last
    /// attempt fail may be fixed, so its wait is over.
    pub fn connections_changed(&self, provider: &str) {
        self.state().retry_after.remove(provider);
        self.wake.notify_one();
    }

    /// CodeBuddy's saved limits, so a restart does not fall back to the
    /// committed ones for up to six hours.
    fn restore_codebuddy(&self) {
        if let Some(saved) = self.read_saved(codebuddy::PROVIDER)
            && let Some(metadata) = saved["metadata"].as_array()
        {
            codebuddy::install(metadata);
        }
    }

    fn read_saved(&self, provider: &str) -> Option<Value> {
        let wanted = HashSet::from([provider.to_string()]);
        self.db
            .with_conn(|conn| read_provider_catalogs(conn, &wanted))
            .inspect_err(|error| tracing::warn!("[MODEL_SYNC] saved list unreadable: {error}"))
            .ok()?
            .remove(provider)
    }

    fn scan(self: &Arc<Self>) {
        let providers = match self.db.with_conn(list_catalog_providers) {
            Ok(providers) => providers,
            Err(error) => {
                tracing::warn!("[MODEL_SYNC] provider scan failed: {error}");
                return;
            }
        };
        let live: HashMap<String, Option<i64>> = providers
            .into_iter()
            .filter(|p| supports_live_catalog(&p.provider))
            .map(|p| (p.provider, p.synced_at))
            .collect();
        {
            let mut state = self.state();
            state.retry_after.retain(|p, _| live.contains_key(p));
            state.last_failed.retain(|p, _| live.contains_key(p));
        }
        for (provider, synced_at) in live {
            if self.is_due(&provider, synced_at) {
                // The fetch runs on its own task, so the handle can go.
                drop(self.request(&provider, false));
            }
        }
    }

    fn is_due(&self, provider: &str, synced_at: Option<i64>) -> bool {
        let now = now_ms();
        let waiting = self
            .state()
            .retry_after
            .get(provider)
            .is_some_and(|until| *until > now);
        !waiting && synced_at.is_none_or(|at| now - at >= SYNC_INTERVAL_MS)
    }

    /// The provider's models: the saved list while it is fresh, else a new one.
    /// `force` skips both the freshness check and the retry wait.
    pub async fn get(self: &Arc<Self>, provider: &str, force: bool) -> ProviderModels {
        self.request(provider, force).await
    }

    /// Join the running fetch for `provider`, or start one. It runs on its own
    /// task: a closed browser tab must not cancel a fetch others wait for.
    fn request(self: &Arc<Self>, provider: &str, force: bool) -> Pending {
        let mut state = self.state();
        if let Some(pending) = state.pending.get(provider) {
            return pending.clone();
        }
        let sync = Arc::clone(self);
        let owned = provider.to_string();
        let task = tokio::spawn(async move {
            let _guard = PendingGuard {
                sync: &sync,
                provider: &owned,
            };
            sync.sync(&owned, force).await
        });
        let pending = async move {
            task.await
                .unwrap_or_else(|_| ProviderModels::warning("Could not load models."))
        }
        .boxed()
        .shared();
        state.pending.insert(provider.to_string(), pending.clone());
        pending
    }

    async fn sync(&self, provider: &str, force: bool) -> ProviderModels {
        let previous = self.read_saved(provider);
        let synced_at = previous.as_ref().and_then(|p| p["syncedAt"].as_i64());
        if !force && !self.is_due(provider, synced_at) {
            return previous.as_ref().map_or_else(
                || ProviderModels::warning("Previous sync failed. Use Refresh to retry."),
                ProviderModels::saved,
            );
        }

        let (retry_ms, failure) = match self.refresh(provider).await {
            Ok(fresh) => {
                let mut state = self.state();
                state.retry_after.remove(provider);
                state.last_failed.remove(provider);
                return fresh;
            }
            Err(failure) => failure,
        };
        self.state()
            .retry_after
            .insert(provider.to_string(), now_ms() + retry_ms);
        match previous {
            // Models fetched but not saved are newer than the saved ones.
            Some(previous) if failure.models.is_empty() => ProviderModels {
                warning: Some("Could not sync models. Showing the last saved list.".into()),
                ..ProviderModels::saved(&previous)
            },
            _ => failure,
        }
    }

    /// Fetch and save. A failure carries the wait before the next attempt.
    async fn refresh(&self, provider: &str) -> Result<ProviderModels, (i64, ProviderModels)> {
        let _slot = self.slots.acquire().await;
        let connections = self
            .db
            .with_conn(|conn| get_provider_connections(conn, Some(provider), Some(true)))
            .unwrap_or_default();
        let last_failed = self.state().last_failed.get(provider).cloned();
        let Some(connection) = select_catalog_account(&connections, last_failed.as_deref()) else {
            let result = ProviderModels::warning("No available account for model sync.");
            return Err((UNAVAILABLE_DELAY_MS, result));
        };
        if let Some(id) = connection["id"].as_str() {
            self.state()
                .last_failed
                .insert(provider.to_string(), id.to_string());
        }

        let found = match (self.discover)(self.db.clone(), connection.clone()).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("[MODEL_SYNC] {provider}: {}", error.message);
                let result = ProviderModels {
                    warning: Some(error.message.clone()),
                    error: Some(error),
                    ..ProviderModels::default()
                };
                return Err((RETRY_DELAY_MS, result));
            }
        };
        if found.models.is_empty() {
            let result = ProviderModels::warning("Provider returned no models.");
            return Err((RETRY_DELAY_MS, result));
        }

        let synced_at = now_ms();
        let mut entry = json!({
            "provider": provider, "models": found.models, "syncedAt": synced_at,
        });
        if !found.metadata.is_empty() {
            entry["metadata"] = json!(found.metadata);
        }
        let saved = self
            .db
            .write(|tx| save_provider_catalog(tx, connection, &entry));
        match saved {
            Ok(true) => {}
            Ok(false) => {
                let result = ProviderModels::warning("Connection changed.");
                return Err((UNAVAILABLE_DELAY_MS, result));
            }
            Err(error) => {
                tracing::warn!("[MODEL_SYNC] {provider}: list not saved: {error}");
                let result = ProviderModels {
                    models: found.models,
                    warning: Some("Could not save models.".into()),
                    ..ProviderModels::default()
                };
                return Err((RETRY_DELAY_MS, result));
            }
        }
        if provider == codebuddy::PROVIDER {
            codebuddy::install(&found.metadata);
        }
        Ok(ProviderModels {
            models: found.models,
            synced_at: Some(synced_at),
            ..ProviderModels::default()
        })
    }
}

/// The saved lists behind these connections, completed with the committed rows a
/// provider leaves out. Paused connections contribute nothing.
pub fn saved_models_by_provider(
    conn: &router_db::rusqlite::Connection,
    connections: &[Value],
) -> router_db::DbResult<HashMap<String, Vec<Value>>> {
    let active: HashSet<String> = connections
        .iter()
        .filter(|c| c["isActive"] != false)
        .filter_map(|c| c["provider"].as_str())
        .filter(|provider| supports_live_catalog(provider))
        .map(str::to_string)
        .collect();
    let saved = read_provider_catalogs(conn, &active)?;
    Ok(saved
        .into_iter()
        .map(|(provider, entry)| {
            let live = entry["models"].as_array().map_or(&[][..], Vec::as_slice);
            let models = merge_static_models(&provider, live);
            (provider, models)
        })
        .collect())
}

/// Clears the in-flight entry even when the fetch panics; a leftover one would
/// answer every later request with that failure.
struct PendingGuard<'a> {
    sync: &'a ProviderModelSync,
    provider: &'a str,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.sync.state().pending.remove(self.provider);
    }
}

/// The account that answers for its provider: working ones before untested ones,
/// in priority order, starting after the one that failed last.
pub fn select_catalog_account<'a>(
    connections: &'a [Value],
    last_failed: Option<&str>,
) -> Option<&'a Value> {
    let now = now_ms();
    let is_past = |key: &str, c: &Value| parse_time_ms(c.get(key)).is_some_and(|ms| ms <= now);
    let has = |key: &str, c: &Value| c[key].as_str().is_some_and(|s| !s.is_empty());
    let status = |c: &Value| c["testStatus"].as_str().unwrap_or("").to_string();
    let (healthy, untested): (Vec<_>, Vec<_>) = connections
        .iter()
        .filter(|c| {
            let limited = c["rateLimitedUntil"].is_string() && !is_past("rateLimitedUntil", c);
            let expired = !has("apiKey", c) && !has("refreshToken", c) && is_past("expiresAt", c);
            let broken = matches!(
                status(c).as_str(),
                "error" | "expired" | "failed" | "invalid"
            );
            (has("apiKey", c) || has("accessToken", c))
                && c["isActive"] != false
                && !limited
                && !expired
                && !broken
                && get_earliest_model_lock_until(c).is_none()
        })
        .partition(|c| matches!(status(c).as_str(), "active" | "success"));
    let ordered: Vec<&Value> = healthy.into_iter().chain(untested).collect();
    let next = last_failed
        .and_then(|id| ordered.iter().position(|c| c["id"] == id))
        .map_or(0, |failed| failed + 1);
    ordered.get(next).or(ordered.first()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use router_db::repos::connections::{create_provider_connection, update_provider_connection};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn account(id: &str, status: &str) -> Value {
        json!({ "id": id, "apiKey": "k", "isActive": true, "testStatus": status })
    }

    #[test]
    fn the_account_choice_prefers_working_ones_and_moves_on() {
        let mut limited = account("limited", "active");
        limited["rateLimitedUntil"] = json!("2999-01-01T00:00:00.000Z");
        let mut locked = account("locked", "active");
        locked["modelLock_x"] = json!("2999-01-01T00:00:00.000Z");
        let mut lapsed = account("lapsed", "active");
        lapsed["apiKey"] = Value::Null;
        lapsed["accessToken"] = json!("t");
        lapsed["expiresAt"] = json!("2001-01-01T00:00:00.000Z");
        let list = [
            limited,
            locked,
            lapsed,
            account("broken", "error"),
            account("new", "unknown"),
            account("good", "active"),
        ];
        let pick = |failed| select_catalog_account(&list, failed).map(|c| c["id"].clone());
        assert_eq!(pick(None), Some(json!("good")));
        assert_eq!(pick(Some("good")), Some(json!("new")));
        assert_eq!(pick(Some("new")), Some(json!("good")), "wraps around");
        assert_eq!(select_catalog_account(&list[..4], None), None);
    }

    /// A sync over a scratch database whose fetches answer from `script`, the
    /// last entry repeating.
    struct Bench {
        sync: Arc<ProviderModelSync>,
        calls: Arc<Mutex<Vec<String>>>,
        path: std::path::PathBuf,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.sync.db.close();
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn bench(names: &[&str], script: Vec<Result<Vec<&'static str>, u16>>) -> Bench {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nrr-model-sync-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let db = Db::open(path.join("data.sqlite"), 2).unwrap();
        db.with_conn(router_db::migrations::ensure_schema).unwrap();
        for name in names {
            let data = json!({
                "provider": "deepseek", "authType": "apikey", "name": name,
                "apiKey": format!("key-{name}"), "testStatus": "active",
            });
            db.write(|tx| create_provider_connection(tx, &data))
                .unwrap();
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&calls);
        let discover: Discover = Arc::new(move |_, conn| {
            let mut log = log.lock().unwrap();
            let answer = script[log.len().min(script.len() - 1)].clone();
            log.push(conn["name"].as_str().unwrap_or("").to_string());
            async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                match answer {
                    Ok(ids) => Ok(Discovery {
                        models: ids.iter().map(|id| json!({ "id": id })).collect(),
                        metadata: Vec::new(),
                    }),
                    Err(status) => Err(DiscoveryError {
                        status,
                        message: format!("Failed to fetch models: {status}"),
                    }),
                }
            }
            .boxed()
        });
        Bench {
            sync: Arc::new(ProviderModelSync::with_discover(db, discover)),
            calls,
            path,
        }
    }

    impl Bench {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        async fn get(&self, force: bool) -> ProviderModels {
            self.sync.get("deepseek", force).await
        }
    }

    #[tokio::test]
    async fn concurrent_callers_share_one_fetch_and_then_the_saved_list() {
        let bench = bench(&["one", "two"], vec![Ok(vec!["a"])]);
        let (first, second) = tokio::join!(bench.get(false), bench.get(true));
        assert_eq!(first, second);
        assert!(first.synced_at.is_some() && first.warning.is_none());
        assert_eq!(bench.get(false).await, first, "read back from the database");
        assert_eq!(bench.calls().len(), 1);

        bench.get(true).await;
        assert_eq!(bench.calls().len(), 2, "Refresh fetches again");
    }

    #[tokio::test]
    async fn a_failure_keeps_the_saved_list_and_moves_to_the_next_account() {
        let bench = bench(
            &["one", "two"],
            vec![Ok(vec!["a"]), Err(500), Ok(vec!["b"])],
        );
        bench.get(false).await;
        let failed = bench.get(true).await;
        assert_eq!(failed.models, [json!({ "id": "a" })]);
        assert!(failed.warning.is_some() && failed.synced_at.is_some());
        let recovered = bench.get(true).await;
        assert_eq!(recovered.models, [json!({ "id": "b" })]);
        assert_eq!(bench.calls(), ["one", "one", "two"]);
    }

    #[tokio::test]
    async fn a_provider_that_never_answered_waits_until_its_account_changes() {
        let bench = bench(&["one"], vec![Err(401), Ok(vec!["a"])]);
        let failed = bench.get(false).await;
        assert_eq!(failed.error.unwrap().status, 401);
        let waiting = bench.get(false).await;
        assert!(waiting.models.is_empty() && waiting.warning.is_some());
        assert_eq!(bench.calls().len(), 1, "no hammering");

        bench.sync.connections_changed("deepseek");
        assert_eq!(bench.get(false).await.models.len(), 1);
    }

    #[tokio::test]
    async fn an_empty_reply_never_replaces_a_saved_list() {
        let bench = bench(&["one"], vec![Ok(vec!["a"]), Ok(vec![])]);
        bench.get(false).await;
        assert_eq!(bench.get(true).await.models, [json!({ "id": "a" })]);
    }

    #[tokio::test]
    async fn the_scan_fetches_only_providers_that_are_due() {
        let bench = bench(&["one"], vec![Ok(vec!["a"])]);
        bench.sync.scan();
        bench.get(false).await;
        bench.sync.scan();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(bench.calls().len(), 1);

        // Seven hours later the saved list is stale.
        let stale = json!({
            "provider": "deepseek", "models": [{ "id": "a" }],
            "syncedAt": now_ms() - 7 * 60 * 60 * 1000,
        });
        let conn = bench
            .sync
            .db
            .with_conn(|c| get_provider_connections(c, Some("deepseek"), None))
            .unwrap()
            .remove(0);
        bench
            .sync
            .db
            .write(|tx| save_provider_catalog(tx, &conn, &stale))
            .unwrap();
        bench.sync.scan();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(bench.calls().len(), 2);

        // A paused provider is left alone.
        let id = conn["id"].as_str().unwrap();
        bench
            .sync
            .db
            .write(|tx| update_provider_connection(tx, id, &json!({ "isActive": false })))
            .unwrap();
        bench
            .sync
            .db
            .write(|tx| router_db::kv_store::clear(tx, "providerModels"))
            .unwrap();
        bench.sync.scan();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(bench.calls().len(), 2);
    }
}

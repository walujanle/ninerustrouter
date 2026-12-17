//! Each database pool shares a routing snapshot across all its connections.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::driver::Db;
use crate::error::DbResult;
use crate::repos::{aliases, combos, nodes, settings};

// The SQLite row hook covers local edits. The TTL picks up writes from 9router
// and other connections to the shared file outside this pool.
const TTL: Duration = Duration::from_secs(2);

/// The settings and model configuration used by the request path.
#[derive(Debug, Default)]
pub struct ConfigSnapshot {
    pub settings: Value,
    pub combos: Vec<Value>,
    pub aliases: Map<String, Value>,
    pub custom_models: Vec<Value>,
    pub nodes: Vec<Value>,
}

struct Cached {
    snapshot: Arc<ConfigSnapshot>,
    loaded_at: Instant,
}

#[derive(Default)]
struct CacheState {
    entry: Option<Cached>,
    generation: u64,
}

#[derive(Default)]
pub(crate) struct ConfigCache {
    state: RwLock<CacheState>,
}

impl ConfigCache {
    pub(crate) fn cached(&self) -> Option<Arc<ConfigSnapshot>> {
        let state = self.state.read().unwrap_or_else(|e| e.into_inner());
        state
            .entry
            .as_ref()
            .filter(|entry| entry.loaded_at.elapsed() < TTL)
            .map(|entry| Arc::clone(&entry.snapshot))
    }

    pub(crate) fn invalidate(&self) {
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.entry = None;
    }

    pub(crate) fn load(&self, db: &Db) -> DbResult<Arc<ConfigSnapshot>> {
        let generation = self
            .state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .generation;
        let snapshot = Arc::new(load(db)?);
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        // An edit can commit while SQLite is returning the old read snapshot.
        if state.generation == generation {
            state.entry = Some(Cached {
                snapshot: Arc::clone(&snapshot),
                loaded_at: Instant::now(),
            });
        }
        Ok(snapshot)
    }
}

fn load(db: &Db) -> DbResult<ConfigSnapshot> {
    db.with_conn(|conn| {
        // One read transaction keeps settings and routing tables from different
        // revisions from being combined into the same cached snapshot.
        let tx = conn.unchecked_transaction()?;
        let config = ConfigSnapshot {
            settings: settings::get_settings(&tx)?,
            combos: combos::get_combos(&tx)?,
            aliases: match aliases::get_model_aliases(&tx)? {
                Value::Object(aliases) => aliases,
                _ => Map::new(),
            },
            nodes: nodes::get_provider_nodes(&tx, None)?,
            custom_models: aliases::get_custom_models(&tx)?,
        };
        tx.commit()?;
        Ok(config)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations::ensure_schema;
    use serde_json::json;

    #[test]
    fn snapshot_is_shared_by_connections_and_isolated_by_pool() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let first = Db::open(dir.path().join("first.sqlite"), 2).unwrap();
        let second = Db::open(dir.path().join("second.sqlite"), 2).unwrap();
        first.with_conn(ensure_schema).unwrap();
        second.with_conn(ensure_schema).unwrap();
        first
            .write(|tx| settings::update_settings(tx, json!({"requireApiKey": false})))
            .unwrap();
        let snapshot = rt.block_on(first.config_snapshot()).unwrap();
        first
            .with_conn(|_| {
                first.with_conn(|_| {
                    assert!(Arc::ptr_eq(
                        &snapshot,
                        &rt.block_on(first.config_snapshot())?
                    ));
                    Ok(())
                })
            })
            .unwrap();
        assert_ne!(
            snapshot.settings["requireApiKey"],
            rt.block_on(second.config_snapshot()).unwrap().settings["requireApiKey"]
        );
    }

    #[test]
    fn committed_config_writes_invalidate_the_snapshot() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let db = Db::open(":memory:", 1).unwrap();
        db.with_conn(ensure_schema).unwrap();
        let prior = rt.block_on(db.config_snapshot()).unwrap();
        db.write(|tx| {
            settings::update_settings(tx, json!({"requireApiKey": false}))?;
            assert!(Arc::ptr_eq(&prior, &db.cached_config().unwrap()));
            Ok(())
        })
        .unwrap();
        assert!(db.cached_config().is_none());
        assert_eq!(
            rt.block_on(db.config_snapshot()).unwrap().settings["requireApiKey"],
            false
        );

        db.with_conn(|conn| settings::update_settings(conn, json!({"requireApiKey": true})))
            .unwrap();
        assert_eq!(
            rt.block_on(db.config_snapshot()).unwrap().settings["requireApiKey"],
            true
        );
    }
}

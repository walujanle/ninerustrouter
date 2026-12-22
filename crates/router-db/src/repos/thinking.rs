//! The replay cache for provider reasoning.
//!
//! Some providers sign or encrypt their reasoning and expect it back on the
//! next turn, and many clients drop it. A completed turn is stored here for a
//! week and put back when the same conversation continues.
//!
//! Rows are encrypted with a key that lives beside the database, never in it,
//! so a copied or exported database does not carry readable reasoning. Every
//! failure is a miss: a request must work the same without this cache.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::driver::Db;
use crate::error::{DbError, DbResult};

const TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MAX_ROWS: i64 = 30_000;
const MAX_BYTES: i64 = 128 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 3 * 1024 * 1024;
const KEY_BYTES: usize = 32;
const IV_BYTES: usize = 12;
const TAG_BYTES: usize = 16;

/// One entry to store. A `None` value deletes the entry.
#[derive(Debug, Clone, PartialEq)]
pub struct ThinkingChange {
    pub kind: &'static str,
    pub id: Value,
    pub value: Option<Value>,
}

pub struct ThinkingStore {
    db: Db,
    key_file: PathBuf,
    key: OnceLock<LessSafeKey>,
}

impl ThinkingStore {
    /// The key file sits in the data directory's `auth` folder, one level above
    /// the folder that holds the database.
    pub fn new(db: Db) -> Self {
        let db_dir = db.path().parent().unwrap_or(db.path());
        let data_dir = db_dir.parent().unwrap_or(db_dir);
        Self {
            key_file: data_dir.join("auth").join("thinking-cache.key"),
            key: OnceLock::new(),
            db,
        }
    }

    pub fn read(&self, kind: &str, id: &Value) -> Option<Value> {
        self.try_read(kind, id).unwrap_or_else(|_| {
            warn_unavailable();
            None
        })
    }

    /// Store one completed turn in a single transaction. Returns whether the
    /// changes were written.
    pub fn write(&self, changes: &[ThinkingChange]) -> bool {
        if changes.is_empty() {
            return false;
        }
        let written = self.try_write(changes);
        if written.is_err() {
            warn_unavailable();
        }
        written.is_ok()
    }

    /// Drop what has expired. Called hourly, so an idle install forgets too.
    pub fn prune_expired(&self) {
        let now = crate::time::now_ms();
        let expired = self.db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM thinkingCache WHERE expiresAt <= ?1)",
                [now],
                |row| row.get::<_, bool>(0),
            )?)
        });
        let pruned = match expired {
            Ok(true) => self.db.write(|tx| prune(tx, now)),
            Ok(false) => Ok(()),
            Err(error) => Err(error),
        };
        if pruned.is_err() {
            warn_unavailable();
        }
    }

    fn try_read(&self, kind: &str, id: &Value) -> DbResult<Option<Value>> {
        let key = cache_key(kind, id);
        let row: Option<(String, i64)> = self.db.with_conn(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT payload, expiresAt FROM thinkingCache \
                 WHERE key = ?1 AND expiresAt > ?2 AND sizeBytes <= ?3",
            )?;
            Ok(stmt
                .query_row(
                    params![key, crate::time::now_ms(), MAX_ENTRY_BYTES as i64],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?)
        })?;
        let Some((payload, expires_at)) = row else {
            return Ok(None);
        };
        let mut data = STANDARD.decode(payload).map_err(|_| unreadable())?;
        if data.len() < IV_BYTES + TAG_BYTES {
            return Err(unreadable());
        }
        let (iv, sealed) = data.split_at_mut(IV_BYTES);
        let nonce = Nonce::try_assume_unique_for_key(iv).map_err(|_| unreadable())?;
        let plain = self
            .cipher()?
            .open_in_place(nonce, aad(&key, expires_at), sealed)
            .map_err(|_| unreadable())?;
        serde_json::from_slice(plain)
            .map(Some)
            .map_err(|_| unreadable())
    }

    fn try_write(&self, changes: &[ThinkingChange]) -> DbResult<()> {
        let now = crate::time::now_ms();
        let expires_at = now + TTL_MS;
        // Sealed before the transaction, which other writers wait for.
        let rows = changes
            .iter()
            .map(|change| {
                let key = cache_key(change.kind, &change.id);
                let payload = match &change.value {
                    Some(value) => Some(self.seal(&key, expires_at, value)?),
                    None => None,
                };
                Ok((key, change.kind, payload))
            })
            .collect::<DbResult<Vec<_>>>()?;
        self.db.write(|tx| {
            for (key, kind, payload) in &rows {
                match payload {
                    None => tx.execute("DELETE FROM thinkingCache WHERE key = ?1", [key])?,
                    Some(payload) => tx.execute(
                        "INSERT OR REPLACE INTO thinkingCache(key, kind, expiresAt, sizeBytes, payload) \
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![key, kind, expires_at, payload.len() as i64, payload],
                    )?,
                };
            }
            prune(tx, now)
        })
    }

    fn seal(&self, key: &str, expires_at: i64, value: &Value) -> DbResult<String> {
        let mut iv = [0u8; IV_BYTES];
        rand::rng().fill_bytes(&mut iv);
        let mut sealed = value.to_string().into_bytes();
        self.cipher()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(iv),
                aad(key, expires_at),
                &mut sealed,
            )
            .map_err(|_| unreadable())?;
        let mut data = iv.to_vec();
        data.append(&mut sealed);
        let payload = STANDARD.encode(data);
        if payload.len() > MAX_ENTRY_BYTES {
            return Err(DbError::ThinkingCache("oversized entry"));
        }
        Ok(payload)
    }

    fn cipher(&self) -> DbResult<&LessSafeKey> {
        if let Some(key) = self.key.get() {
            return Ok(key);
        }
        let key = self.load_key()?;
        Ok(self.key.get_or_init(|| key))
    }

    /// Read the installation key, creating it on first use. The exclusive
    /// create keeps two processes on one data directory from replacing each
    /// other's key.
    fn load_key(&self) -> DbResult<LessSafeKey> {
        let io = |error| DbError::io(&self.key_file, error);
        if !self.key_file.exists() {
            if let Some(dir) = self.key_file.parent() {
                crate::paths::create_private_dir(dir).map_err(io)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&self.key_file) {
                Ok(mut file) => {
                    let mut fresh = [0u8; KEY_BYTES];
                    rand::rng().fill_bytes(&mut fresh);
                    file.write_all(&fresh).map_err(io)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io(error)),
            }
        }
        let mut bytes = Vec::with_capacity(KEY_BYTES);
        std::fs::File::open(&self.key_file)
            .and_then(|file| file.take(KEY_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(io)?;
        // `UnboundKey` refuses any other length.
        let key = UnboundKey::new(&AES_256_GCM, &bytes)
            .map_err(|_| DbError::ThinkingCache("invalid local key"))?;
        Ok(LessSafeKey::new(key))
    }
}

/// The expiry is authenticated with the row, so editing it does not extend an
/// entry's life.
fn aad(key: &str, expires_at: i64) -> Aad<Vec<u8>> {
    Aad::from(format!("{key}:{expires_at}").into_bytes())
}

fn cache_key(kind: &str, id: &Value) -> String {
    let digest = Sha256::digest(json!([kind, id]).to_string());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn unreadable() -> DbError {
    DbError::ThinkingCache("unreadable entry")
}

/// Once per process: the cache is optional and a broken one fails every turn.
fn warn_unavailable() {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!("[THINKING] Local replay storage unavailable; skipping cached thinking");
    }
}

fn prune(conn: &Connection, now: i64) -> DbResult<()> {
    conn.execute("DELETE FROM thinkingCache WHERE expiresAt <= ?1", [now])?;
    let (rows, bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(sizeBytes), 0) FROM thinkingCache",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if rows <= MAX_ROWS && bytes <= MAX_BYTES {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM thinkingCache WHERE rowid IN (
           SELECT id FROM (
             SELECT rowid AS id, ROW_NUMBER() OVER recent AS position, SUM(sizeBytes) OVER recent AS bytes
             FROM thinkingCache WINDOW recent AS (ORDER BY expiresAt DESC, rowid DESC)
           ) WHERE position > ?1 OR bytes > ?2
         )",
        [MAX_ROWS, MAX_BYTES],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, ThinkingStore) {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = crate::paths::Paths::new(dir.path().to_path_buf());
        paths.ensure_dirs().unwrap();
        let db = Db::open(&paths.data_file, 2).unwrap();
        db.with_conn(crate::migrations::ensure_schema).unwrap();
        (dir, ThinkingStore::new(db))
    }

    fn put(id: &str, value: Option<Value>) -> ThinkingChange {
        ThinkingChange {
            kind: "turn",
            id: json!(id),
            value,
        }
    }

    fn sql(store: &ThinkingStore, sql: &str) {
        store
            .db
            .with_conn(|conn| Ok(conn.execute(sql, [])?))
            .unwrap();
    }

    fn count(store: &ThinkingStore) -> i64 {
        store
            .db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM thinkingCache", [], |r| r.get(0))?)
            })
            .unwrap()
    }

    #[test]
    fn an_entry_round_trips_encrypted_and_can_be_deleted() {
        let (dir, store) = store();
        let value = json!({"blocks": ["private thought"]});
        assert!(store.write(&[put("a", Some(value.clone()))]));
        assert_eq!(store.read("turn", &json!("a")), Some(value.clone()));
        assert_eq!(store.read("other", &json!("a")), None);

        let raw: String = store
            .db
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT payload FROM thinkingCache", [], |r| r.get(0))?)
            })
            .unwrap();
        let raw = STANDARD.decode(raw).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"private"));

        // A second process on the same data directory reads the same key.
        let other = ThinkingStore::new(Db::open(store.db.path(), 1).unwrap());
        assert_eq!(other.read("turn", &json!("a")), Some(value));
        assert!(dir.path().join("auth/thinking-cache.key").exists());

        assert!(store.write(&[put("a", None)]));
        assert_eq!(store.read("turn", &json!("a")), None);
        assert!(!store.write(&[]));
    }

    #[test]
    fn a_changed_row_or_key_is_a_miss() {
        let (dir, store) = store();
        store.write(&[put("a", Some(json!(1)))]);
        sql(&store, "UPDATE thinkingCache SET expiresAt = expiresAt + 1");
        assert_eq!(store.read("turn", &json!("a")), None);

        store.write(&[put("a", Some(json!(1)))]);
        std::fs::write(dir.path().join("auth/thinking-cache.key"), [7u8; KEY_BYTES]).unwrap();
        let other = ThinkingStore::new(store.db.clone());
        assert_eq!(other.read("turn", &json!("a")), None);

        std::fs::write(dir.path().join("auth/thinking-cache.key"), b"short").unwrap();
        let other = ThinkingStore::new(store.db.clone());
        assert!(!other.write(&[put("b", Some(json!(1)))]));
    }

    #[test]
    fn expired_and_oversized_entries_are_dropped() {
        let (_dir, store) = store();
        store.write(&[put("old", Some(json!(1))), put("new", Some(json!(2)))]);
        let old = cache_key("turn", &json!("old"));
        sql(
            &store,
            &format!("UPDATE thinkingCache SET expiresAt = 1 WHERE key = '{old}'"),
        );
        assert_eq!(store.read("turn", &json!("old")), None);
        store.prune_expired();
        assert_eq!(count(&store), 1);

        // One oversized change refuses the whole turn.
        let huge = json!("x".repeat(MAX_ENTRY_BYTES));
        assert!(!store.write(&[put("c", Some(json!(3))), put("d", Some(huge))]));
        assert_eq!(count(&store), 1);

        // The total size is capped, newest first.
        sql(
            &store,
            &format!("UPDATE thinkingCache SET sizeBytes = {MAX_BYTES}"),
        );
        store.write(&[put("e", Some(json!(5)))]);
        assert_eq!(count(&store), 1);
        assert_eq!(store.read("turn", &json!("e")), Some(json!(5)));
    }
}

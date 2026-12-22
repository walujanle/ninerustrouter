//! The daily models.dev catalog sync and its reader half.
//!
//! Downloads the catalog, keeps only what differs from the hand-written tables,
//! and writes two files next to the database. Failures are swallowed on purpose:
//! a stale or missing file just means the hand tables keep deciding on their own.
//!
//! The reader installs itself into `catalog::catalog`'s `refine` hook so the hot
//! per-request capability lookup picks up the synced values.

use std::collections::HashMap;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::Duration;

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value, json, value::RawValue};
use tokio::sync::Mutex;

use crate::catalog::catalog::{self, Capabilities};
use crate::executors::http::tls_builder;
use crate::providers::registry::registry;
use crate::utils::in_flight::InFlightGuard;
use router_db::time::now_ms;

/// `CATALOG_URL`.
const CATALOG_URL: &str = "https://models.dev/api.json";
/// `FETCH_TIMEOUT_MS`.
const FETCH_TIMEOUT_MS: Duration = Duration::from_secs(60);
/// `SYNC_INTERVAL_MS`.
pub const SYNC_INTERVAL_MS: Duration = Duration::from_secs(24 * 60 * 60);
/// `STARTUP_DELAY_MS`.
const STARTUP_DELAY_MS: Duration = Duration::from_secs(60);
/// `RETRY_DELAY_MS`.
const RETRY_DELAY_MS: Duration = Duration::from_secs(30 * 60);
/// `CATALOG_VERSION` — bumped when the file schema changes.
pub const CATALOG_VERSION: i64 = 3;
/// `LIMIT_TOLERANCE`.
const LIMIT_TOLERANCE: f64 = 0.1;

pub(crate) const OPENCODE: &str = "opencode";
const OPENCODE_CATALOG_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OPENCODE_CATALOG_BYTES: usize = 2 * 1024 * 1024;
const MAX_OPENCODE_MODELS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OpenCodeModel {
    pub(crate) context_window: Option<i64>,
    pub(crate) max_output: Option<i64>,
    pub(crate) reasoning: bool,
    pub(crate) tools: bool,
}

type OpenCodeModels = IndexMap<String, OpenCodeModel>;
static OPENCODE_MODELS: StdMutex<Option<Arc<OpenCodeModels>>> = StdMutex::new(None);

pub(crate) fn opencode_models() -> Option<Arc<OpenCodeModels>> {
    OPENCODE_MODELS.lock().ok()?.as_ref().map(Arc::clone)
}

pub fn is_opencode_free_model(id: &str) -> bool {
    (id.ends_with("-free") || id == "big-pickle") && id != "deepseek-v4-flash-free"
}

fn parse_opencode_models(data: &Value) -> OpenCodeModels {
    let Some(models) = data
        .get("models")
        .and_then(Value::as_array)
        .or_else(|| data.get("data").and_then(Value::as_array))
    else {
        return IndexMap::new();
    };
    models
        .iter()
        .filter_map(|model| {
            let id = model
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| model.get("name").and_then(Value::as_str))?;
            if !is_opencode_free_model(id) {
                return None;
            }
            let positive_limit = |path| {
                model
                    .pointer(path)
                    .and_then(Value::as_i64)
                    .filter(|n| *n > 0)
            };
            let supported = |path| model.pointer(path).and_then(Value::as_bool) == Some(true);
            Some((
                id.to_string(),
                OpenCodeModel {
                    context_window: positive_limit("/limit/context"),
                    max_output: positive_limit("/limit/output"),
                    reasoning: supported("/capabilities/reasoning/supported"),
                    tools: supported("/capabilities/tools/supported"),
                },
            ))
        })
        .take(MAX_OPENCODE_MODELS)
        .collect()
}

async fn refresh_opencode_models() -> Option<()> {
    let provider = registry().get(OPENCODE)?;
    let url = provider.extra.get("modelsFetcher")?.get("url")?.as_str()?;
    let client = tls_builder()
        .timeout(OPENCODE_CATALOG_TIMEOUT)
        .build()
        .ok()?;
    let mut response = client
        .get(url)
        .header("x-opencode-client", "desktop")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_OPENCODE_CATALOG_BYTES - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    let data = serde_json::from_slice(&body).ok()?;
    let models = parse_opencode_models(&data);
    if !models.is_empty() {
        *OPENCODE_MODELS.lock().ok()? = Some(Arc::new(models));
        catalog::invalidate_catalog();
    }
    Some(())
}

/// `MODALITY_BY_INPUT`: models.dev input modality onto our capability key.
fn modality_key(input: &str) -> Option<&'static str> {
    Some(match input {
        "image" => "vision",
        "pdf" => "pdf",
        "audio" => "audioInput",
        "video" => "videoInput",
        _ => return None,
    })
}

/// `PROVIDER_ALIASES`: 9router id onto its models.dev id.
fn provider_alias(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "kimi" => "moonshotai",
        "kimi-cn" => "moonshotai-cn",
        "zhipu" => "zhipuai",
        "hunyuan" => "tencent",
        "doubao" => "volcengine",
        "cloudflare-ai" => "cloudflare-workers-ai",
        _ => return None,
    })
}

/// `"zai-org/GLM-4.6V:free" -> "glm-4.6v"`.
fn base_id(model_id: &str) -> String {
    let without_vendor = model_id.rsplit('/').next().unwrap_or(model_id);
    without_vendor
        .to_lowercase()
        .split(':')
        .next()
        .unwrap_or("")
        .to_string()
}

fn write_atomic(file: &Path, contents: &Value) -> io::Result<u64> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    let mut writer = BufWriter::new(std::fs::File::create(&tmp)?);
    serde_json::to_writer(&mut writer, contents)?;
    writer.flush()?;
    let bytes = writer.get_ref().metadata()?.len();
    drop(writer);
    std::fs::rename(&tmp, file)?;
    Ok(bytes)
}

type Catalog = IndexMap<String, IndexMap<String, CatalogModel>>;
type RawObject<'a> = IndexMap<String, &'a RawValue>;

#[derive(Default, Deserialize)]
#[serde(default)]
struct CatalogModel {
    modalities: Value,
    limit: Value,
    #[serde(deserialize_with = "present_value")]
    reasoning: Option<Value>,
}

fn present_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

fn parse_catalog(text: &str) -> serde_json::Result<Catalog> {
    let raw = serde_json::from_str::<RawObject<'_>>(text)?;
    Ok(raw
        .into_iter()
        .map(|(id, provider)| {
            let models = serde_json::from_str::<RawObject<'_>>(provider.get())
                .ok()
                .and_then(|fields| fields.get("models").copied())
                .and_then(|models| serde_json::from_str::<RawObject<'_>>(models.get()).ok())
                .unwrap_or_default();
            let models = models
                .into_iter()
                .map(|(id, model)| (id, parse_catalog_model(model.get())))
                .collect();
            (id, models)
        })
        .collect())
}

fn parse_catalog_model(text: &str) -> CatalogModel {
    if !text.starts_with('{') {
        return CatalogModel::default();
    }
    // Project these fields during parsing so metadata such as cost, names and
    // release dates never becomes an allocated JSON tree.
    serde_json::from_str(text).unwrap_or_else(|_| {
        // Keep the permissive last-value behavior for duplicate JSON keys.
        let mut value = serde_json::from_str::<Value>(text).unwrap_or_default();
        CatalogModel {
            modalities: value
                .get_mut("modalities")
                .map(Value::take)
                .unwrap_or_default(),
            limit: value.get_mut("limit").map(Value::take).unwrap_or_default(),
            reasoning: value.get_mut("reasoning").map(Value::take),
        }
    })
}

/// `slim(catalog)`: the trimmed copy the add-models skill reads.
fn slim(catalog: &Catalog) -> Value {
    let mut out = Map::new();
    for (provider_id, entries) in catalog {
        let mut models = Map::new();
        for (model_id, model) in entries {
            let mut row = Map::new();
            let inputs = model
                .modalities
                .get("input")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter(|x| x.as_str() != Some("text"))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            row.insert("i".into(), Value::Array(inputs));
            if let Some(c) = model.limit.get("context") {
                row.insert("c".into(), c.clone());
            }
            if let Some(o) = model.limit.get("output") {
                row.insert("o".into(), o.clone());
            }
            if let Some(reasoning) = model
                .reasoning
                .as_ref()
                .filter(|r| **r != Value::Bool(false))
            {
                row.insert("r".into(), reasoning.clone());
            }
            models.insert(model_id.clone(), Value::Object(row));
        }
        out.insert(provider_id.clone(), Value::Object(models));
    }
    Value::Object(out)
}

/// One registered model's current capabilities, the baseline `build` compares
/// upstream against.
pub struct Entry {
    provider: String,
    model: String,
    /// `model.contextLength` — the hand table's own number, if it has one.
    context_length: Option<i64>,
    current: Capabilities,
}

/// Snapshot committed capabilities for the delta calculation while requests
/// continue using the current catalog.
fn collect_entries() -> Vec<Entry> {
    let mut entries = Vec::new();
    for provider in registry().entries() {
        let Some(models) = &provider.models else {
            continue;
        };
        for model in models {
            entries.push(Entry {
                provider: provider.id.clone(),
                model: model.id.clone(),
                context_length: model.context_length,
                // The baseline is the hand tables alone. Asking the normal
                // lookup would layer last sync's file on top of them, and
                // detaching the process-wide source to avoid that would
                // resolve every concurrent request against the bare tables
                // for the length of this walk.
                current: catalog::capabilities_without_catalog_source(
                    Some(&provider.id),
                    &model.id,
                ),
            });
        }
    }
    entries
}

/// `build(catalog, entries)`: the models and providers delta tables.
fn build(catalog: &Catalog, entries: &[Entry]) -> (Map<String, Value>, Map<String, Value>) {
    // Upstream id -> the local ids it backs.
    let mut local_ids: HashMap<String, Vec<String>> = HashMap::new();
    for e in entries {
        let upstream = provider_alias(&e.provider)
            .unwrap_or(&e.provider)
            .to_string();
        let locals = local_ids.entry(upstream).or_default();
        if !locals.contains(&e.provider) {
            locals.push(e.provider.clone());
        }
    }

    let registry_ids: std::collections::HashSet<_> = entries
        .iter()
        .map(|entry| entry.provider.as_str())
        .collect();
    let mut providers: Map<String, Value> = Map::new();
    let mut by_provider = HashMap::new();
    let mut models: Map<String, Value> = Map::new();
    for (provider_id, entries) in catalog {
        let fallback = vec![provider_id.clone()];
        let locals = local_ids.get(provider_id).unwrap_or(&fallback);
        let mut models_by_id = HashMap::new();
        let mut gateway_limits = Map::new();
        let mut seen = std::collections::HashSet::new();
        for (model_id, model) in entries {
            let id = base_id(model_id);
            models_by_id.insert(id.clone(), model);
            if !registry_ids.contains(provider_id.as_str()) {
                let mut limits = Map::new();
                for (input, output) in [("context", "contextWindow"), ("output", "maxOutput")] {
                    if let Some(tokens) = model.limit[input].as_i64().filter(|tokens| *tokens > 0) {
                        limits.insert(output.into(), json!(tokens));
                    }
                }
                if !limits.is_empty() {
                    gateway_limits.insert(model_id.clone(), Value::Object(limits.clone()));
                    gateway_limits
                        .entry(id.clone())
                        .or_insert(Value::Object(limits));
                }
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            let mut declared = Map::new();
            if let Some(inputs) = model.modalities.get("input").and_then(Value::as_array) {
                for input in inputs {
                    if let Some(key) = input.as_str().and_then(modality_key) {
                        declared.insert(key.into(), Value::Bool(true));
                    }
                }
            }
            if !declared.is_empty() {
                let declared = Value::Object(declared);
                for local in locals {
                    models.insert(format!("{local}:{id}"), declared.clone());
                }
                if !locals.contains(provider_id) {
                    models.insert(format!("{provider_id}:{id}"), declared);
                }
            }
        }
        if !gateway_limits.is_empty() {
            providers.insert(provider_id.clone(), Value::Object(gateway_limits));
        }
        by_provider.insert(provider_id.as_str(), models_by_id);
    }

    for e in entries {
        let alias = provider_alias(&e.provider);
        let upstream = if catalog.contains_key(&e.provider) {
            Some(e.provider.as_str())
        } else {
            alias.filter(|a| catalog.contains_key(*a))
        };
        let Some(upstream) = upstream else { continue };
        let Some(entry) = by_provider
            .get(upstream)
            .and_then(|m| m.get(&base_id(&e.model)))
        else {
            continue;
        };

        let mut delta = Map::new();
        let context = entry.limit.get("context").and_then(Value::as_f64);
        let output = entry.limit.get("output").and_then(Value::as_f64);
        // Absent or 0 context length is the guard: a hand table that already
        // names a context length keeps it.
        let has_context_length = e.context_length.is_some_and(|v| v != 0);
        if let Some(c) = context
            && c > 0.0
            && !has_context_length
            && (c - e.current.context_window as f64).abs() / e.current.context_window as f64
                > LIMIT_TOLERANCE
        {
            delta.insert("contextWindow".into(), json!(c as i64));
        }
        if let Some(o) = output
            && o > 0.0
            && (o - e.current.max_output as f64).abs() / e.current.max_output as f64
                > LIMIT_TOLERANCE
        {
            delta.insert("maxOutput".into(), json!(o as i64));
        }
        if !delta.is_empty() {
            providers
                .entry(e.provider.clone())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .expect("just inserted an object")
                .insert(e.model.clone(), Value::Object(delta));
        }
    }

    (models, providers)
}

/// `getSyncState()`.
#[derive(Debug, Clone)]
pub struct SyncState {
    pub running: bool,
    pub last_sync: Option<i64>,
    pub last_error: Option<String>,
    pub last_result: Option<Value>,
    pub etag: Option<String>,
    pub file_version: Option<i64>,
    pub file: String,
    pub url: String,
    pub interval_ms: i64,
}

struct Inner {
    running: AtomicBool,
    last_sync: AtomicI64,
    last_error: Mutex<Option<String>>,
    last_result: Mutex<Option<Value>>,
    etag: Mutex<Option<String>>,
    file_version: AtomicI64,
    data_dir: PathBuf,
}

static INNER: LazyLock<Inner> = LazyLock::new(|| Inner {
    running: AtomicBool::new(false),
    last_sync: AtomicI64::new(0),
    last_error: Mutex::new(None),
    last_result: Mutex::new(None),
    etag: Mutex::new(None),
    file_version: AtomicI64::new(0),
    data_dir: router_db::paths::resolve_data_dir(),
});

fn catalog_file() -> PathBuf {
    INNER.data_dir.join("model-catalog.json")
}
fn catalog_raw_file() -> PathBuf {
    INNER.data_dir.join("model-catalog-raw.json")
}

/// `getSyncState()`.
pub async fn get_sync_state() -> SyncState {
    SyncState {
        running: INNER.running.load(Ordering::SeqCst),
        last_sync: Some(INNER.last_sync.load(Ordering::SeqCst)).filter(|v| *v > 0),
        last_error: INNER.last_error.lock().await.clone(),
        last_result: INNER.last_result.lock().await.clone(),
        etag: INNER.etag.lock().await.clone(),
        file_version: Some(INNER.file_version.load(Ordering::SeqCst)).filter(|v| *v > 0),
        file: catalog_file().to_string_lossy().to_string(),
        url: CATALOG_URL.to_string(),
        interval_ms: SYNC_INTERVAL_MS.as_millis() as i64,
    }
}

/// `syncModelCatalog()`: one sync, or `None` when it could not complete.
pub async fn sync_model_catalog() -> Option<Value> {
    // The guard clears `running` on drop, so a panic in `run_sync` cannot leave
    // the flag set and disable every later sync for the life of the process.
    let _guard = InFlightGuard::acquire(&INNER.running)?;
    let (result, _) = tokio::join!(run_sync(), refresh_opencode_models());
    result
}

async fn run_sync() -> Option<Value> {
    let client = tls_builder().timeout(FETCH_TIMEOUT_MS).build().ok()?;
    let mut req = client.get(CATALOG_URL).header("accept", "application/json");
    let etag = INNER.etag.lock().await.clone();
    let file_version = INNER.file_version.load(Ordering::SeqCst);
    if let Some(tag) = &etag
        && file_version == CATALOG_VERSION
    {
        req = req.header("if-none-match", tag);
    }

    let response = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return fail(format!("{e}")).await;
        }
    };

    let result = if response.status().as_u16() == 304 {
        json!({ "status": "unchanged" })
    } else if !response.status().is_success() {
        return fail(format!("HTTP {}", response.status().as_u16())).await;
    } else {
        let new_etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let Ok(text) =
            crate::executors::http::limited_text(response, crate::executors::http::MAX_JSON_BYTES)
                .await
        else {
            return fail("failed to read body".to_string()).await;
        };
        let Ok(catalog) = parse_catalog(&text) else {
            return fail("invalid catalog JSON".to_string()).await;
        };
        drop(text);

        let entries = collect_entries();
        let (models, providers) = build(&catalog, &entries);
        let (model_count, provider_count) = (models.len(), providers.len());
        let mut serialized = json!({
            "v": CATALOG_VERSION,
            "etag": new_etag,
            "syncedAt": now_ms(),
        });
        serialized["models"] = Value::Object(models);
        serialized["providers"] = Value::Object(providers);
        let Ok(bytes) = write_atomic(&catalog_file(), &serialized) else {
            return fail("failed to write catalog".to_string()).await;
        };
        drop(serialized);

        if write_atomic(&catalog_raw_file(), &slim(&catalog)).is_err() {
            return fail("failed to write catalog".to_string()).await;
        }
        drop(catalog);

        *INNER.etag.lock().await = new_etag.clone();
        INNER.file_version.store(CATALOG_VERSION, Ordering::SeqCst);
        // Rebuild the lookup index from the file just written. This is the one
        // place the file changes under the process, so the request path never
        // needs to stat it.
        refresh_catalog_index();
        catalog::invalidate_catalog();
        json!({
            "status": "updated",
            "etag": new_etag,
            "bytes": bytes,
            "models": model_count,
            "providers": provider_count,
        })
    };

    INNER.last_sync.store(now_ms(), Ordering::SeqCst);
    *INNER.last_error.lock().await = None;
    *INNER.last_result.lock().await = Some(result.clone());
    Some(result)
}

async fn fail(message: String) -> Option<Value> {
    *INNER.last_error.lock().await = Some(message);
    None
}

/// `restoreEtag()`: resume from the etag the last run wrote into the file.
fn restore_etag() {
    let Ok(text) = std::fs::read_to_string(catalog_file()) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let etag = parsed
        .get("etag")
        .and_then(Value::as_str)
        .map(str::to_string);
    let version = parsed.get("v").and_then(Value::as_i64).unwrap_or(1);
    let last = std::fs::metadata(catalog_file())
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    if let Ok(mut e) = INNER.etag.try_lock() {
        *e = etag;
    }
    INNER.file_version.store(version, Ordering::SeqCst);
    INNER.last_sync.store(last, Ordering::SeqCst);
}

/// `startModelCatalogSync()`: schedule the recurring sync. `MODEL_CATALOG_SYNC=off`
/// disables it.
pub fn start_model_catalog_sync() {
    if std::env::var("MODEL_CATALOG_SYNC")
        .map(|v| v.eq_ignore_ascii_case("off"))
        .unwrap_or(false)
    {
        return;
    }
    restore_etag();
    tokio::spawn(async move {
        let mut delay = STARTUP_DELAY_MS;
        loop {
            tokio::time::sleep(delay).await;
            delay = if sync_model_catalog().await.is_some() {
                SYNC_INTERVAL_MS
            } else {
                RETRY_DELAY_MS
            };
        }
    });
}

/// The synced catalog, flattened into the two lookups the request path makes.
///
/// The capability lookup runs two or three times per request, and the file is
/// ~263 KB. The previous reader deep-cloned the whole parsed tree (every model
/// and provider) on every call, so one request paid several full-tree copies;
/// that was the dominant per-request cost whenever a synced catalog existed.
///
/// `Index` holds only the delta rows the sync writes, and the cache hands out an
/// `Arc`, so a lookup is one mutex acquire plus a refcount bump. The file is
/// read once, at install and after each sync: nothing on the request path
/// touches the filesystem.
struct Index {
    /// `"{provider}:{base_id}"` -> declared modality flags.
    modalities: HashMap<String, Map<String, Value>>,
    /// `provider` -> `model` -> limits delta.
    limits: HashMap<String, HashMap<String, Map<String, Value>>>,
}

static CATALOG_CACHE: LazyLock<StdMutex<Option<Arc<Index>>>> =
    LazyLock::new(|| StdMutex::new(None));

/// Build the flat lookup index from a parsed catalog file.
fn build_index(parsed: &Value) -> Index {
    let mut modalities = HashMap::new();
    if let Some(models) = parsed.get("models").and_then(Value::as_object) {
        for (key, value) in models {
            if let Some(map) = value.as_object() {
                modalities.insert(key.clone(), map.clone());
            }
        }
    }
    let mut limits = HashMap::new();
    if let Some(providers) = parsed.get("providers").and_then(Value::as_object) {
        for (provider, models) in providers {
            let Some(models) = models.as_object() else {
                continue;
            };
            let mut by_model = HashMap::with_capacity(models.len());
            for (model, delta) in models {
                if let Some(map) = delta.as_object() {
                    by_model.insert(model.clone(), map.clone());
                }
            }
            limits.insert(provider.clone(), by_model);
        }
    }
    Index { modalities, limits }
}

/// Read and index the catalog file now, replacing the cache.
///
/// Run at startup and after writing the file. Missing or unreadable files leave
/// capability resolution on the committed tables.
fn refresh_catalog_index() {
    let index = std::fs::read_to_string(catalog_file())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|parsed| Arc::new(build_index(&parsed)));
    if let Ok(mut cache) = CATALOG_CACHE.lock() {
        *cache = index;
    }
}

/// The current index. Startup and successful syncs are the only writers.
fn catalog_index() -> Option<Arc<Index>> {
    CATALOG_CACHE.lock().ok()?.as_ref().map(Arc::clone)
}

/// `installCatalogSource()`: hand the reader to `catalog::catalog`.
pub async fn install_catalog_source() {
    // Build once at install time so the first request does not pay for it.
    refresh_catalog_index();
    catalog::set_catalog_source(Some(catalog::CatalogSource {
        get_modalities: |provider, model| {
            let index = catalog_index()?;
            index
                .modalities
                .get(&format!("{provider}:{}", base_id(model)))
                .cloned()
                .map(Value::Object)
        },
        get_limits: |provider, model| {
            let index = catalog_index()?;
            let by_provider = index.limits.get(provider)?;
            by_provider
                .get(model)
                .or_else(|| by_provider.get(base_id(model).as_str()))
                .cloned()
                .map(Value::Object)
        },
    }));
}

/// `catalog-sync` route's GET body: the state plus a summary of the file.
pub async fn sync_status() -> Value {
    let state = get_sync_state().await;
    let catalog = std::fs::read_to_string(catalog_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|parsed| {
            json!({
                "syncedAt": parsed.get("syncedAt").cloned().unwrap_or(Value::Null),
                "models": parsed.get("models").and_then(Value::as_object).map_or(0, |m| m.len()),
                "providers": parsed.get("providers").and_then(Value::as_object).map_or(0, |m| m.len()),
                "bytes": std::fs::metadata(catalog_file()).map(|m| m.len()).unwrap_or(0),
            })
        });
    json!({
        "running": state.running,
        "lastSync": state.last_sync,
        "lastError": state.last_error,
        "lastResult": state.last_result,
        "etag": state.etag,
        "fileVersion": state.file_version,
        "file": state.file,
        "url": state.url,
        "intervalMs": state.interval_ms,
        "catalog": catalog,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_code_catalog_keeps_only_free_ids_and_positive_limits() {
        let models = parse_opencode_models(&json!({"models": [
            {"id": "paid"},
            {"id": "deepseek-v4-flash-free"},
            {"name": "big-pickle", "limit": {"output": 0}},
            {"id": "new-free", "limit": {"context": 1_048_576, "output": 65_536},
             "capabilities": {"reasoning": {"supported": true}, "tools": {"supported": true}}}
        ]}));
        assert_eq!(
            models.keys().map(String::as_str).collect::<Vec<_>>(),
            ["big-pickle", "new-free"]
        );
        assert_eq!(models["big-pickle"].max_output, None);
        assert_eq!(
            models["new-free"],
            OpenCodeModel {
                context_window: Some(1_048_576),
                max_output: Some(65_536),
                reasoning: true,
                tools: true,
            }
        );
    }

    #[test]
    fn base_id_strips_vendor_and_tag() {
        assert_eq!(base_id("zai-org/GLM-4.6V:free"), "glm-4.6v");
        assert_eq!(base_id("claude-opus-4"), "claude-opus-4");
    }

    /// The request path must not deep-clone the catalog per lookup.
    ///
    /// The reader used to return a copy of the whole parsed file on every call,
    /// and the capability lookup runs several times per request. `Index` is the
    /// flat projection of the two delta tables, so a lookup is a map hit plus
    /// the row it names, and the cached `Arc` is shared.
    #[test]
    fn the_index_projects_only_the_two_delta_tables() {
        let parsed = json!({
            "syncedAt": "t",
            "models": {
                "kimi:kimi-k3": {"vision": true},
                "moonshotai:kimi-k3": {"vision": true},
            },
            "providers": {
                "kimi": {"kimi-k3": {"contextWindow": 200000}},
            },
            "ignored": {"big": "payload"},
        });
        let index = build_index(&parsed);
        assert_eq!(index.modalities.len(), 2);
        assert_eq!(
            index.modalities.get("kimi:kimi-k3"),
            Some(&json!({"vision": true}).as_object().unwrap().clone())
        );
        assert_eq!(
            index.limits.get("kimi").and_then(|m| m.get("kimi-k3")),
            Some(
                &json!({"contextWindow": 200000})
                    .as_object()
                    .unwrap()
                    .clone()
            )
        );
        assert!(
            index
                .modalities
                .get("kimi:kimi-k3")
                .is_some_and(|m| !m.contains_key("ignored")),
            "the unrelated top-level key must not be projected"
        );
    }

    #[test]
    fn build_files_modalities_under_local_and_upstream_ids() {
        let catalog = parse_catalog(&json!({
            "moonshotai": { "models": {
                "kimi-k3": { "modalities": { "input": ["text", "image"] }, "limit": { "context": 200000, "output": 32000 } }
            }}
        }).to_string())
        .unwrap();
        let entries = vec![Entry {
            provider: "kimi".into(),
            model: "kimi-k3".into(),
            context_length: None,
            current: Capabilities {
                vision: false,
                pdf: false,
                audio_input: false,
                video_input: false,
                image_output: false,
                audio_output: false,
                search: false,
                tools: true,
                reasoning: false,
                thinking_format: None,
                thinking_can_disable: false,
                thinking_range: None,
                thinking_effort_supported: false,
                context_window: 100_000,
                max_output: 32_000,
                thinking_levels: None,
            },
        }];
        let (models, providers) = build(&catalog, &entries);
        // `kimi` aliases to `moonshotai`, so the modality lands under both.
        assert_eq!(models["kimi:kimi-k3"]["vision"], json!(true));
        assert_eq!(models["moonshotai:kimi-k3"]["vision"], json!(true));
        // 200000 vs 100000 is a 100% delta, well over the 10% tolerance.
        assert_eq!(providers["kimi"]["kimi-k3"]["contextWindow"], json!(200000));
        // Output matches, so it is not emitted.
        assert!(providers["kimi"]["kimi-k3"].get("maxOutput").is_none());
    }

    #[test]
    fn slim_drops_text_and_shortens_keys() {
        let catalog = parse_catalog(r#"{
            "p": {"models": {
                "m": {"modalities": {"input": ["text", "image"]}, "limit": {"context": 10, "output": 5}, "reasoning": true},
                "explicit-null": {"reasoning": null},
                "missing": {},
                "duplicate": {"reasoning": false, "reasoning": true},
                "invalid-model": ["ignored"]
            }},
            "empty-provider": null
        }"#).unwrap();
        let out = slim(&catalog);
        assert_eq!(out["p"]["m"]["i"], json!(["image"]));
        assert_eq!(out["p"]["m"]["c"], json!(10));
        assert_eq!(out["p"]["m"]["r"], json!(true));
        assert_eq!(out["p"]["explicit-null"].get("r"), Some(&Value::Null));
        assert_eq!(out["p"]["missing"].get("r"), None);
        assert_eq!(out["p"]["duplicate"]["r"], json!(true));
        assert_eq!(out["p"]["invalid-model"], json!({"i": []}));
        assert_eq!(out["empty-provider"], json!({}));
    }
}

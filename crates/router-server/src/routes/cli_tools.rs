//! The three kept CLI-tool writers: `cli-tools/{claude,codex,hermes}-settings`.
//!
//! Each mutates files in the user's real home directory, so the guard routes
//! them through `LOCAL_ONLY_PATHS` and each path gets its own write lock. The
//! other 22 writers the dashboard offered left with their tools.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use axum::Json;
use axum::response::{IntoResponse, Response};
use dashmap::DashMap;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::error::{ApiError, JsonBody};

/// The exa MCP server entry the Claude writer installs. Cowork is dropped, so
/// the one entry is inlined rather than carrying the whole plugin catalogue.
const EXA_MCP_URL: &str = "https://mcp.exa.ai/mcp";

/// One lock per resolved path, so two concurrent writes to the same dotfile
/// serialise while writes to different files still overlap.
static LOCKS: LazyLock<DashMap<PathBuf, std::sync::Arc<Mutex<()>>>> = LazyLock::new(DashMap::new);

async fn lock_for(path: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    let entry = LOCKS
        .entry(path.to_path_buf())
        .or_insert_with(|| std::sync::Arc::new(Mutex::new(())))
        .clone();
    entry.lock_owned().await
}

/// The user's home directory. `HOME` wins so tests can point at a temp dir;
/// `dirs::home_dir` is the real path.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(dirs::home_dir)
}

/// `which`/`where` probe, falling back to a file-exists check.
fn installed(binary: &str, fallback: &Path) -> bool {
    if which::which(binary).is_ok() {
        return true;
    }
    fallback.exists()
}

/// Parse JSON, tolerating a trailing comma before a closing brace or bracket.
fn parse_jsonc(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().or_else(|| {
        let stripped = strip_trailing_commas(text);
        serde_json::from_str(&stripped).ok()
    })
}

/// Drop a comma that is followed only by whitespace and a closing brace or
/// bracket. Text inside a JSON string is copied as is.
fn strip_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if in_string {
            in_string = escaped || c != '"';
            escaped = c == '\\' && !escaped;
        } else if c == '"' {
            in_string = true;
        } else if c == ',' && text[i + 1..].trim_start().starts_with(['}', ']']) {
            continue;
        }
        out.push(c);
    }
    out
}

/// `baseUrl.endsWith("/v1") ? baseUrl : baseUrl + "/v1"`.
fn normalize_base_url(base: &str) -> String {
    if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The file's text, or `None` when it does not exist. A file that exists but
/// cannot be read is an error, so a writer never mistakes it for an empty one.
fn read_existing(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn unparsable(path: &Path, reason: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(format!(
        "{} was left unchanged because it could not be parsed: {reason}",
        path.display()
    ))
}

/// The JSON object in a user's config file, empty when there is no file yet.
fn read_json_object(path: &Path) -> std::io::Result<serde_json::Map<String, Value>> {
    match read_existing(path)? {
        Some(text) if !text.trim().is_empty() => match parse_jsonc(&text) {
            Some(Value::Object(map)) => Ok(map),
            _ => Err(unparsable(path, "expected a JSON object")),
        },
        _ => Ok(serde_json::Map::new()),
    }
}

/// Replace a config file in one step, so a crash cannot leave half of it.
///
/// A symlinked dotfile keeps its link, and the file keeps its permissions. A new
/// file is private to the user because these files hold API keys.
fn write_text(path: &Path, contents: &str) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".ninerustrouter.tmp");
    let tmp = target.with_file_name(name);
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp)?;
        std::io::Write::write_all(&mut file, contents.as_bytes())?;
        if let Ok(existing) = std::fs::metadata(&target) {
            file.set_permissions(existing.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Pretty-print a value as 2-space-indented JSON.
fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string())
}

// ── Claude Code ───────────────────────────────────────────────────────────

/// `RESET_ENV_KEYS`.
const CLAUDE_RESET_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "API_TIMEOUT_MS",
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
];

fn claude_settings_path() -> Option<PathBuf> {
    home().map(|h| h.join(".claude").join("settings.json"))
}

fn claude_json_path() -> Option<PathBuf> {
    home().map(|h| h.join(".claude.json"))
}

/// `writeClaudeJsonMcp(mcpServers)`: merge or drop the `exa` entry, keeping the
/// rest of `~/.claude.json`.
fn write_claude_json_mcp(mcp_servers: Option<Value>) -> std::io::Result<()> {
    let Some(path) = claude_json_path() else {
        return Ok(());
    };
    let mut data = read_json_object(&path)?;

    match mcp_servers.and_then(|v| v.as_object().cloned()) {
        Some(servers) if !servers.is_empty() => {
            let mut existing = data
                .get("mcpServers")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (k, v) in servers {
                existing.insert(k, v);
            }
            data.insert("mcpServers".into(), Value::Object(existing));
        }
        _ => {
            if let Some(servers) = data.get_mut("mcpServers").and_then(Value::as_object_mut) {
                servers.shift_remove("exa");
                if servers.is_empty() {
                    data.shift_remove("mcpServers");
                }
            }
        }
    }
    write_text(&path, &pretty(&Value::Object(data)))
}

/// `GET /api/cli-tools/claude-settings`.
pub async fn claude_get() -> Response {
    let Some(settings_path) = claude_settings_path() else {
        return Json(json!({ "installed": false, "settings": null, "message": "Claude CLI is not installed" }))
            .into_response();
    };
    if !installed("claude", &settings_path) {
        return Json(json!({
            "installed": false,
            "settings": null,
            "message": "Claude CLI is not installed",
        }))
        .into_response();
    }

    let settings = read_text(&settings_path).and_then(|t| parse_jsonc(&t));
    let has_9router = settings
        .as_ref()
        .and_then(|s| s.get("env"))
        .and_then(|e| e.get("ANTHROPIC_BASE_URL"))
        .is_some();
    let exa_enabled = claude_json_path()
        .and_then(|p| read_text(&p))
        .and_then(|t| parse_jsonc(&t))
        .and_then(|v| v.get("mcpServers").cloned())
        .and_then(|m| m.get("exa").cloned())
        .is_some();

    Json(json!({
        "installed": true,
        "settings": settings.unwrap_or(Value::Null),
        "has9Router": has_9router,
        "exaMcpEnabled": exa_enabled,
        "settingsPath": settings_path.to_string_lossy(),
    }))
    .into_response()
}

/// Merge a posted `env` into Claude Code's settings. An empty value removes its
/// key, and a setting that was not posted keeps its value.
fn merge_claude_env(
    settings: &mut serde_json::Map<String, Value>,
    env: serde_json::Map<String, Value>,
    compact_window: Option<&Value>,
) {
    const COMPACT_WINDOW: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
    let mut merged = settings
        .get("env")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let window = compact_window.map(|window| (COMPACT_WINDOW.to_string(), window.clone()));
    for (key, value) in env.into_iter().chain(window) {
        if !is_truthy(&value) {
            merged.shift_remove(&key);
            continue;
        }
        let value = match value {
            Value::String(base) if key == "ANTHROPIC_BASE_URL" => {
                Value::String(normalize_base_url(&base))
            }
            // Claude Code reads environment values as text.
            Value::Number(number) => Value::String(number.to_string()),
            other => other,
        };
        merged.insert(key, value);
    }
    settings.insert("hasCompletedOnboarding".into(), Value::Bool(true));
    settings.insert("env".into(), Value::Object(merged));
}

/// `POST /api/cli-tools/claude-settings`.
pub async fn claude_post(JsonBody(body): JsonBody) -> Response {
    let Value::Object(body) = body else {
        return ApiError::bad_request("Invalid request body").into_response();
    };
    let Some(env) = body.get("env").and_then(Value::as_object).cloned() else {
        return ApiError::bad_request("Invalid env object").into_response();
    };
    let Some(settings_path) = claude_settings_path() else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&settings_path).await;

    let mut current = match read_json_object(&settings_path) {
        Ok(current) => current,
        Err(e) => {
            return ApiError::internal(format!("Failed to update claude settings: {e}"))
                .into_response();
        }
    };
    merge_claude_env(&mut current, env, body.get("autoCompactWindow"));

    if let Err(e) = write_text(&settings_path, &pretty(&Value::Object(current))) {
        return ApiError::internal(format!("Failed to update claude settings: {e}"))
            .into_response();
    }
    // Absent means "leave it": the terminal menu sends only the model it changed.
    if let Some(enabled) = body.get("exaMcpEnabled") {
        let mcp =
            is_truthy(enabled).then(|| json!({ "exa": { "type": "http", "url": EXA_MCP_URL } }));
        if let Err(e) = write_claude_json_mcp(mcp) {
            return ApiError::internal(format!("Failed to update claude settings: {e}"))
                .into_response();
        }
    }
    Json(json!({ "success": true, "message": "Settings updated successfully" })).into_response()
}

/// `DELETE /api/cli-tools/claude-settings`.
pub async fn claude_delete() -> Response {
    let Some(settings_path) = claude_settings_path() else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&settings_path).await;

    if !settings_path.exists() {
        return Json(json!({ "success": true, "message": "No settings file to reset" }))
            .into_response();
    }
    let mut current = match read_json_object(&settings_path) {
        Ok(current) => current,
        Err(e) => {
            return ApiError::internal(format!("Failed to reset claude settings: {e}"))
                .into_response();
        }
    };
    if let Some(env) = current.get_mut("env").and_then(Value::as_object_mut) {
        for key in CLAUDE_RESET_ENV_KEYS {
            env.shift_remove(*key);
        }
        if env.is_empty() {
            current.shift_remove("env");
        }
    }
    if let Err(e) = write_text(&settings_path, &pretty(&Value::Object(current))) {
        return ApiError::internal(format!("Failed to reset claude settings: {e}")).into_response();
    }
    if let Err(e) = write_claude_json_mcp(None) {
        return ApiError::internal(format!("Failed to reset claude settings: {e}")).into_response();
    }
    Json(json!({ "success": true, "message": "Settings reset successfully" })).into_response()
}

// ── Codex ─────────────────────────────────────────────────────────────────

fn codex_dir() -> Option<PathBuf> {
    home().map(|h| h.join(".codex"))
}
fn codex_config_path() -> Option<PathBuf> {
    codex_dir().map(|d| d.join("config.toml"))
}
fn codex_auth_path() -> Option<PathBuf> {
    codex_dir().map(|d| d.join("auth.json"))
}

/// True when the config declares a `9router` model provider.
fn codex_has_9router(config: &str) -> bool {
    config.contains("model_provider = \"9router\"") || config.contains("[model_providers.9router]")
}

/// Set `a.b.c = value` in a `toml_edit` document, creating tables as needed.
/// Inline tables (`a = { b = 1 }`) are extended rather than replaced.
fn set_dotted(doc: &mut toml_edit::DocumentMut, dotted: &str, value: toml_edit::Item) {
    let (parents, key) = dotted.rsplit_once('.').unwrap_or(("", dotted));
    let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
    for part in parents.split('.').filter(|p| !p.is_empty()) {
        let item = table.entry(part).or_insert_with(toml_edit::table);
        if !item.is_table_like() {
            *item = toml_edit::table();
        }
        table = item.as_table_like_mut().expect("just ensured a table");
    }
    table.insert(key, value);
}

fn remove_dotted(doc: &mut toml_edit::DocumentMut, dotted: &str) {
    let (parents, key) = dotted.rsplit_once('.').unwrap_or(("", dotted));
    let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
    for part in parents.split('.').filter(|p| !p.is_empty()) {
        match table.get_mut(part).and_then(|i| i.as_table_like_mut()) {
            Some(t) => table = t,
            None => return,
        }
    }
    table.remove(key);
}

/// `GET /api/cli-tools/codex-settings`.
pub async fn codex_get() -> Response {
    let Some(config_path) = codex_config_path() else {
        return Json(
            json!({ "installed": false, "config": null, "message": "Codex CLI is not installed" }),
        )
        .into_response();
    };
    if !installed("codex", &config_path) {
        return Json(json!({
            "installed": false,
            "config": null,
            "message": "Codex CLI is not installed",
        }))
        .into_response();
    }
    let config = read_text(&config_path);
    let has = config.as_deref().is_some_and(codex_has_9router);
    Json(json!({
        "installed": true,
        "config": config.map_or(Value::Null, Value::String),
        "has9Router": has,
        "configPath": config_path.to_string_lossy(),
    }))
    .into_response()
}

/// `POST /api/cli-tools/codex-settings`.
pub async fn codex_post(JsonBody(body): JsonBody) -> Response {
    let Value::Object(body) = body else {
        return ApiError::bad_request("Invalid request body").into_response();
    };
    let str_of = |k: &str| {
        body.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let (Some(base_url), Some(api_key), Some(model)) =
        (str_of("baseUrl"), str_of("apiKey"), str_of("model"))
    else {
        return ApiError::bad_request("baseUrl, apiKey and model are required").into_response();
    };
    let subagent = str_of("subagentModel").unwrap_or(model);
    let Some(config_path) = codex_config_path() else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&config_path).await;

    let parsed = read_existing(&config_path).and_then(|text| {
        text.unwrap_or_default()
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| unparsable(&config_path, e))
    });
    let mut doc = match parsed {
        Ok(doc) => doc,
        Err(e) => {
            return ApiError::internal(format!("Failed to update codex settings: {e}"))
                .into_response();
        }
    };

    doc["model"] = toml_edit::value(model);
    doc["model_provider"] = toml_edit::value("9router");

    let mut provider = toml_edit::Table::new();
    provider["name"] = toml_edit::value("NineRustRouter");
    provider["base_url"] = toml_edit::value(normalize_base_url(base_url));
    provider["wire_api"] = toml_edit::value("responses");
    let mut headers = toml_edit::Table::new();
    headers["Authorization"] = toml_edit::value(format!("Bearer {api_key}"));
    provider["http_headers"] = toml_edit::Item::Table(headers);
    set_dotted(
        &mut doc,
        "model_providers.9router",
        toml_edit::Item::Table(provider),
    );

    remove_dotted(&mut doc, "agents.subagent");
    set_dotted(
        &mut doc,
        "agents.default_subagent_model",
        toml_edit::value(subagent),
    );

    if let Err(e) = write_text(&config_path, &doc.to_string()) {
        return ApiError::internal(format!("Failed to update codex settings: {e}")).into_response();
    }
    Json(json!({
        "success": true,
        "message": "Codex settings applied successfully!",
        "configPath": config_path.to_string_lossy(),
    }))
    .into_response()
}

/// `DELETE /api/cli-tools/codex-settings`.
pub async fn codex_delete() -> Response {
    let Some(config_path) = codex_config_path() else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&config_path).await;

    let Some(text) = read_text(&config_path) else {
        return Json(json!({ "success": true, "message": "No config file to reset" }))
            .into_response();
    };
    let mut doc = match text.parse::<toml_edit::DocumentMut>() {
        Ok(d) => d,
        Err(e) => {
            return ApiError::internal(format!("Failed to reset codex settings: {e}"))
                .into_response();
        }
    };

    if doc.get("model_provider").and_then(|i| i.as_str()) == Some("9router") {
        doc.remove("model");
        doc.remove("model_provider");
    }
    remove_dotted(&mut doc, "model_providers.9router");
    remove_dotted(&mut doc, "agents.default_subagent_model");
    remove_dotted(&mut doc, "agents.subagent");

    if let Err(e) = write_text(&config_path, &doc.to_string()) {
        return ApiError::internal(format!("Failed to reset codex settings: {e}")).into_response();
    }

    if let Some(auth_path) = codex_auth_path()
        && let Some(auth_text) = read_text(&auth_path)
        && let Some(mut auth) = serde_json::from_str::<Value>(&auth_text)
            .ok()
            .and_then(|v| v.as_object().cloned())
    {
        auth.shift_remove("OPENAI_API_KEY");
        auth.shift_remove("auth_mode");
        let _ = if auth.is_empty() {
            std::fs::remove_file(&auth_path)
        } else {
            write_text(&auth_path, &pretty(&Value::Object(auth)))
        };
    }

    Json(json!({ "success": true, "message": "NineRustRouter settings removed successfully" }))
        .into_response()
}

// ── Hermes Agent ──────────────────────────────────────────────────────────

fn hermes_dir() -> Option<PathBuf> {
    home().map(|h| h.join(".hermes"))
}
fn hermes_config_path() -> Option<PathBuf> {
    hermes_dir().map(|d| d.join("config.yaml"))
}
fn hermes_env_path() -> Option<PathBuf> {
    hermes_dir().map(|d| d.join(".env"))
}

/// The `model:` / `delegation:` / `auxiliary:` block regexes and helpers.
/// Editing stays regex-based on purpose: routing the user's hand-edited YAML
/// through a serializer would reorder keys and drop comments.
mod yaml {
    use regex::{NoExpand, Regex};
    use std::sync::LazyLock;

    pub static MODEL_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^model:[ \t]*\r?\n((?:[ \t]+.*\r?\n?|[ \t]*\r?\n)*)")
            .expect("static pattern")
    });
    pub static DELEGATION_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^delegation:[ \t]*\r?\n((?:[ \t]+.*\r?\n?|[ \t]*\r?\n)*)")
            .expect("static pattern")
    });
    pub static AUX_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^auxiliary:[ \t]*\r?\n((?:(?:[ \t]+.*\r?\n?)|(?:[ \t]*\r?\n))*)")
            .expect("static pattern")
    });
    /// A role name becomes part of the pattern, so it is escaped: the role
    /// arrives from the request body and an unescaped metacharacter would
    /// either panic `Regex::new` or match the wrong block.
    pub fn aux_role(role: &str) -> Regex {
        Regex::new(&format!(
            r"(?m)^  {}:[ \t]*\r?\n(?:(?:[ \t]{{4,}}.*\r?\n?)|(?:[ \t]*\r?\n))*",
            regex::escape(role)
        ))
        .expect("static pattern with an escaped role")
    }

    /// Escape a value for a double-quoted YAML scalar.
    ///
    /// The model and base URL come from the request body and are interpolated
    /// into quoted scalars below. Without this a value containing a quote or a
    /// newline closes the scalar and injects further keys into the operator's
    /// `~/.hermes/config.yaml`. Backslash is escaped first, or it would escape
    /// the backslash this function adds. Newlines become the `\n` escape YAML
    /// defines for double-quoted scalars, so the value stays one line.
    fn yaml_scalar(value: &str) -> String {
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t")
    }

    pub fn model_block(model: &str, base: &str) -> String {
        let (model, base) = (yaml_scalar(model), yaml_scalar(base));
        format!(
            "model:\n  default: \"{model}\"\n  provider: \"custom\"\n  base_url: \"{base}\"\n  api_key: ${{OPENAI_API_KEY}}\n"
        )
    }
    pub fn delegation_block(model: &str, base: &str) -> String {
        let (model, base) = (yaml_scalar(model), yaml_scalar(base));
        format!(
            "delegation:\n  model: \"{model}\"\n  provider: \"custom\"\n  base_url: \"{base}\"\n  api_key: ${{OPENAI_API_KEY}}\n"
        )
    }
    pub fn aux_role_block(role: &str, model: &str, base: &str) -> String {
        let (model, base) = (yaml_scalar(model), yaml_scalar(base));
        format!(
            "  {role}:\n    provider: \"custom\"\n    model: \"{model}\"\n    base_url: \"{base}\"\n    api_key: ${{OPENAI_API_KEY}}\n"
        )
    }

    /// Best-effort scalar reader inside a block body.
    fn field(body: &str, key: &str) -> Option<String> {
        let re = Regex::new(&format!(r#"(?m)^[ \t]+{key}:[ \t]*["']?([^"'\r\n]+)["']?"#)).ok()?;
        re.captures(body)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
    }

    pub fn parse_model(yaml: &str) -> Option<serde_json::Value> {
        let caps = MODEL_BLOCK.captures(yaml)?;
        let body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(serde_json::json!({
            "default": field(body, "default"),
            "provider": field(body, "provider"),
            "base_url": field(body, "base_url"),
            "api_key": field(body, "api_key"),
        }))
    }

    pub fn parse_delegation(yaml: &str) -> Option<serde_json::Value> {
        let caps = DELEGATION_BLOCK.captures(yaml)?;
        let body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        Some(serde_json::json!({
            "model": field(body, "model"),
            "provider": field(body, "provider"),
            "base_url": field(body, "base_url"),
        }))
    }

    pub fn parse_aux_roles(yaml: &str) -> serde_json::Map<String, serde_json::Value> {
        let mut roles = serde_json::Map::new();
        let Some(caps) = AUX_BLOCK.captures(yaml) else {
            return roles;
        };
        let body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let sub = Regex::new(
            r"(?m)^  ([A-Za-z0-9_]+):[ \t]*\r?\n((?:(?:[ \t]{4,}.*\r?\n?)|(?:[ \t]*\r?\n))*)",
        )
        .expect("static pattern");
        for caps in sub.captures_iter(body) {
            let role = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let block = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            roles.insert(
                role.to_string(),
                serde_json::json!({
                    "model": field(block, "model"),
                    "provider": field(block, "provider"),
                    "base_url": field(block, "base_url"),
                }),
            );
        }
        roles
    }

    pub fn upsert_model(yaml: &str, block: &str) -> String {
        if MODEL_BLOCK.is_match(yaml) {
            MODEL_BLOCK.replace(yaml, NoExpand(block)).into_owned()
        } else if yaml.is_empty() {
            block.to_string()
        } else {
            format!("{block}\n{yaml}")
        }
    }

    pub fn upsert_delegation(yaml: &str, block: &str) -> String {
        if DELEGATION_BLOCK.is_match(yaml) {
            DELEGATION_BLOCK.replace(yaml, NoExpand(block)).into_owned()
        } else if yaml.is_empty() || yaml.ends_with('\n') {
            format!("{yaml}{block}")
        } else {
            format!("{yaml}\n{block}")
        }
    }

    pub fn remove_delegation(yaml: &str) -> String {
        DELEGATION_BLOCK.replace(yaml, "").into_owned()
    }

    pub fn remove_model(yaml: &str) -> String {
        let stripped = MODEL_BLOCK.replace(yaml, "");
        stripped.trim_start_matches('\n').to_string()
    }

    pub fn upsert_aux(yaml: &str, role: &str, block: &str) -> String {
        let role_re = aux_role(role);
        match AUX_BLOCK.captures(yaml) {
            None => {
                let combined = format!("auxiliary:\n{block}");
                if yaml.is_empty() || yaml.ends_with('\n') {
                    format!("{yaml}{combined}")
                } else {
                    format!("{yaml}\n{combined}")
                }
            }
            Some(caps) => {
                let body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                let new_body = if role_re.is_match(body) {
                    role_re.replace(body, NoExpand(block)).into_owned()
                } else {
                    format!("{body}{block}")
                };
                AUX_BLOCK
                    .replace(yaml, NoExpand(&format!("auxiliary:\n{new_body}")))
                    .into_owned()
            }
        }
    }

    pub fn remove_aux(yaml: &str, role: &str) -> String {
        let Some(caps) = AUX_BLOCK.captures(yaml) else {
            return yaml.to_string();
        };
        let body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let new_body = aux_role(role).replace(body, "").into_owned();
        if new_body.trim().is_empty() {
            AUX_BLOCK.replace(yaml, "").into_owned()
        } else {
            AUX_BLOCK
                .replace(yaml, NoExpand(&format!("auxiliary:\n{new_body}")))
                .into_owned()
        }
    }
}

fn hermes_has_9router(cfg: &Value, addr: std::net::SocketAddr) -> bool {
    let Some(base) = cfg.get("base_url").and_then(Value::as_str) else {
        return false;
    };
    cfg.get("provider").and_then(Value::as_str) == Some("custom")
        && url::Url::parse(base).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && (matches!(
                    url.host_str(),
                    Some("localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]")
                ) || (url.host_str().and_then(crate::state::parse_ip) == Some(addr.ip())
                    && url.port_or_known_default() == Some(addr.port())))
        })
}

/// `GET /api/cli-tools/hermes-settings`.
pub async fn hermes_get(
    axum::extract::State(state): axum::extract::State<crate::AppState>,
) -> Response {
    let Some(config_path) = hermes_config_path() else {
        return Json(json!({ "installed": false, "settings": null, "message": "Hermes Agent is not installed" }))
            .into_response();
    };
    if !installed("hermes", &config_path) {
        return Json(json!({
            "installed": false,
            "settings": null,
            "message": "Hermes Agent is not installed",
        }))
        .into_response();
    }
    let yaml = read_text(&config_path).unwrap_or_default();
    let model = yaml::parse_model(&yaml);
    let delegation = yaml::parse_delegation(&yaml);
    let auxiliary = Value::Object(yaml::parse_aux_roles(&yaml));
    let matches = |cfg: &Value| hermes_has_9router(cfg, state.listener_addr);
    let has = model.as_ref().is_some_and(matches)
        || delegation.as_ref().is_some_and(matches)
        || auxiliary
            .as_object()
            .is_some_and(|m| m.values().any(matches));
    Json(json!({
        "installed": true,
        "settings": {
            "model": model,
            "delegation": delegation,
            "auxiliary": auxiliary,
        },
        "has9Router": has,
        "configPath": config_path.to_string_lossy(),
    }))
    .into_response()
}

/// `POST /api/cli-tools/hermes-settings`.
pub async fn hermes_post(JsonBody(body): JsonBody) -> Response {
    let Value::Object(body) = body else {
        return ApiError::bad_request("Invalid request body").into_response();
    };
    let Some(base_url) = body
        .get("baseUrl")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return ApiError::bad_request("baseUrl and model are required").into_response();
    };

    // `selections` is the current shape; a bare `model` is the legacy CLI caller.
    let selections: Vec<(String, String)> = match body.get("selections").and_then(Value::as_array) {
        Some(arr)
            if arr
                .iter()
                .any(|s| s.get("role").is_some() && s.get("model").is_some()) =>
        {
            arr.iter()
                .filter_map(|s| {
                    Some((
                        s.get("role")?.as_str()?.to_string(),
                        s.get("model")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        }
        _ => match body.get("model").and_then(Value::as_str) {
            Some(m) => vec![("default".to_string(), m.to_string())],
            None => Vec::new(),
        },
    };
    if !selections.iter().any(|(role, _)| role == "default") {
        return ApiError::bad_request("baseUrl and model are required").into_response();
    }
    // A role is written into the YAML as a key and into a `Regex`, so it must
    // match the charset the read path already enforces (`[A-Za-z0-9_]+`).
    // Anything else is refused before it can corrupt the file or the pattern.
    if !selections.iter().all(|(role, _)| {
        !role.is_empty() && role.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) {
        return ApiError::bad_request("invalid role").into_response();
    }

    let api_key = body
        .get("apiKey")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty());
    // A newline would append further variables to the user's `.env`. Reject it
    // rather than strip it: a folded value stores a different key than the one
    // shown.
    if api_key.is_some_and(|key| key.contains(['\n', '\r'])) {
        return ApiError::bad_request("API key must not contain a newline").into_response();
    }

    let (Some(config_path), Some(env_path)) = (hermes_config_path(), hermes_env_path()) else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&config_path).await;
    let normalized = normalize_base_url(base_url);

    let mut new_yaml = match read_existing(&config_path) {
        Ok(existing) => existing.unwrap_or_default(),
        Err(e) => {
            return ApiError::internal(format!("Failed to update hermes settings: {e}"))
                .into_response();
        }
    };
    for (role, model) in &selections {
        new_yaml = match role.as_str() {
            "default" => yaml::upsert_model(&new_yaml, &yaml::model_block(model, &normalized)),
            "delegation" => {
                yaml::upsert_delegation(&new_yaml, &yaml::delegation_block(model, &normalized))
            }
            other => yaml::upsert_aux(
                &new_yaml,
                other,
                &yaml::aux_role_block(other, model, &normalized),
            ),
        };
    }
    if let Err(e) = write_text(&config_path, &new_yaml) {
        return ApiError::internal(format!("Failed to update hermes settings: {e}"))
            .into_response();
    }

    if let Some(api_key) = api_key {
        let existing = match read_existing(&env_path) {
            Ok(existing) => existing.unwrap_or_default(),
            Err(e) => {
                return ApiError::internal(format!("Failed to update hermes settings: {e}"))
                    .into_response();
            }
        };
        let re = regex::Regex::new(r"(?m)^OPENAI_API_KEY=.*$").expect("static pattern");
        let line = format!("OPENAI_API_KEY={api_key}");
        let updated = if re.is_match(&existing) {
            re.replace(&existing, regex::NoExpand(&line)).into_owned()
        } else if !existing.is_empty() && !existing.ends_with('\n') {
            format!("{existing}\n{line}\n")
        } else {
            format!("{existing}{line}\n")
        };
        if let Err(e) = write_text(&env_path, &updated) {
            return ApiError::internal(format!("Failed to update hermes settings: {e}"))
                .into_response();
        }
    }

    Json(json!({
        "success": true,
        "message": "Hermes settings applied successfully!",
        "configPath": config_path.to_string_lossy(),
    }))
    .into_response()
}

/// `DELETE /api/cli-tools/hermes-settings`.
pub async fn hermes_delete() -> Response {
    let Some(config_path) = hermes_config_path() else {
        return ApiError::internal("No home directory").into_response();
    };
    let _guard = lock_for(&config_path).await;

    let Some(yaml) = read_text(&config_path) else {
        return Json(json!({ "success": true, "message": "No config file to reset" }))
            .into_response();
    };

    let mut new_yaml = yaml::remove_model(&yaml);
    new_yaml = yaml::remove_delegation(&new_yaml);
    for (role, cfg) in yaml::parse_aux_roles(&yaml) {
        if cfg.get("provider").and_then(Value::as_str) == Some("custom") {
            new_yaml = yaml::remove_aux(&new_yaml, &role);
        }
    }
    new_yaml = new_yaml.trim_start_matches('\n').to_string();

    if let Err(e) = write_text(&config_path, &new_yaml) {
        return ApiError::internal(format!("Failed to reset hermes settings: {e}")).into_response();
    }
    Json(json!({ "success": true, "message": "NineRustRouter model blocks removed" }))
        .into_response()
}

/// Truthiness as the two body flags the Claude writer reads expect it.
fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_env_changes_only_what_was_posted() {
        let mut settings = json!({
            "theme": "dark",
            "env": {
                "ANTHROPIC_AUTH_TOKEN": "sk-old",
                "ANTHROPIC_DEFAULT_OPUS_MODEL": "cx/old",
                "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "198000",
                "MINE": "kept",
            },
        })
        .as_object()
        .cloned()
        .unwrap();
        let env = json!({
            "ANTHROPIC_BASE_URL": "http://127.0.0.1:20129",
            "ANTHROPIC_AUTH_TOKEN": "sk-new",
            "ANTHROPIC_DEFAULT_OPUS_MODEL": "",
        });
        merge_claude_env(&mut settings, env.as_object().cloned().unwrap(), None);
        assert_eq!(settings["theme"], "dark");
        assert_eq!(
            settings["env"],
            json!({
                "ANTHROPIC_AUTH_TOKEN": "sk-new",
                "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "198000",
                "MINE": "kept",
                "ANTHROPIC_BASE_URL": "http://127.0.0.1:20129/v1",
            })
        );

        merge_claude_env(&mut settings, Default::default(), Some(&json!("")));
        assert!(
            settings["env"]
                .get("CLAUDE_CODE_AUTO_COMPACT_WINDOW")
                .is_none()
        );
    }

    #[test]
    fn trailing_commas_are_stripped() {
        let cleaned = strip_trailing_commas(r#"{"a":1,"b":[1,2,],}"#);
        assert_eq!(cleaned, r#"{"a":1,"b":[1,2]}"#);
        let parsed: Value = serde_json::from_str(&cleaned).unwrap();
        assert_eq!(parsed["b"][1], json!(2));
        // Strings keep their commas, escaped quotes and non-ASCII text.
        assert_eq!(
            strip_trailing_commas(r#"{"a":"\"é,}",}"#),
            r#"{"a":"\"é,}"}"#
        );
    }

    #[test]
    fn a_config_that_cannot_be_parsed_is_an_error_not_an_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(read_json_object(&path).unwrap().is_empty());
        std::fs::write(&path, "{ // comment\n \"a\": 1 }").unwrap();
        assert!(read_json_object(&path).is_err());
        write_text(&path, r#"{"a":1,}"#).unwrap();
        assert_eq!(read_json_object(&path).unwrap()["a"], json!(1));
        // The temporary file does not stay behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn base_url_gets_v1_once() {
        assert_eq!(
            normalize_base_url("http://localhost:20129"),
            "http://localhost:20129/v1"
        );
        assert_eq!(
            normalize_base_url("http://localhost:20129/v1"),
            "http://localhost:20129/v1"
        );
    }

    #[test]
    fn codex_toml_round_trips_unknown_keys() {
        let mut doc: toml_edit::DocumentMut = "[other]\nkeep = 1\n".parse().unwrap();
        set_dotted(
            &mut doc,
            "model_providers.9router",
            toml_edit::Item::Table(toml_edit::Table::new()),
        );
        doc["model_provider"] = toml_edit::value("9router");
        let text = doc.to_string();
        assert!(text.contains("keep = 1"));
        assert!(codex_has_9router(&text));
        // `codex_delete` drops the root pointer only when it names 9router.
        if doc.get("model_provider").and_then(|i| i.as_str()) == Some("9router") {
            doc.remove("model_provider");
        }
        remove_dotted(&mut doc, "model_providers.9router");
        assert!(!codex_has_9router(&doc.to_string()));
        assert!(doc.to_string().contains("keep = 1"));

        let mut inline: toml_edit::DocumentMut = "model_providers = { mine = { name = \"x\" } }\n"
            .parse()
            .unwrap();
        set_dotted(
            &mut inline,
            "model_providers.9router",
            toml_edit::Item::Table(toml_edit::Table::new()),
        );
        assert!(inline["model_providers"].get("9router").is_some());
        assert_eq!(
            inline["model_providers"]["mine"]["name"].as_str(),
            Some("x")
        );
    }

    #[test]
    fn hermes_model_block_upserts_and_removes() {
        let yaml = "other: 1\n";
        let with_model = yaml::upsert_model(yaml, &yaml::model_block("m", "http://x/v1"));
        assert!(with_model.contains("model:"));
        let replaced = yaml::upsert_model(&with_model, &yaml::model_block("m2", "http://x/v1"));
        assert!(replaced.contains("m2"));
        assert_eq!(replaced.matches("model:").count(), 1);
        // The key reference is literal text, not a regex capture to expand.
        assert!(replaced.contains("api_key: ${OPENAI_API_KEY}"));
        let removed = yaml::remove_model(&replaced);
        assert!(!removed.contains("default: \"m2\""));
        assert!(removed.contains("other: 1"));
    }

    #[test]
    fn hermes_aux_role_with_regex_metacharacters_does_not_panic() {
        // The role comes from the request body; an unescaped `(` used to make
        // `aux_role` panic on `Regex::new`.
        let yaml = "auxiliary:\n  fast:\n    provider: \"custom\"\n    model: \"x\"\n    base_url: \"http://localhost:20129/v1\"\n";
        let updated = yaml::upsert_aux(yaml, "a(b", "  a(b:\n    provider: \"custom\"\n");
        assert!(updated.contains("a(b"));
        let removed = yaml::remove_aux(&updated, "a(b");
        assert!(!removed.contains("a(b"));
    }

    #[test]
    fn hermes_recognizes_the_bound_interface() {
        let addr = "[2001:db8::1]:8123".parse().unwrap();
        let matches = |url| hermes_has_9router(&json!({"provider":"custom","base_url":url}), addr);
        assert!(matches("http://[2001:db8::1]:8123/v1"));
        assert!(!matches("http://[2001:db8::1]:8080/v1"));
        assert!(!matches("http://localhost.example.org:8123/v1"));
    }

    #[test]
    fn hermes_aux_roles_parse() {
        let yaml = "auxiliary:\n  fast:\n    provider: \"custom\"\n    model: \"x\"\n    base_url: \"http://localhost:20129/v1\"\n";
        let roles = yaml::parse_aux_roles(yaml);
        assert_eq!(roles["fast"]["model"], json!("x"));
        assert!(hermes_has_9router(
            &roles["fast"],
            "127.0.0.1:20129".parse().unwrap()
        ));
    }

    #[test]
    fn js_truthiness_matches() {
        assert!(is_truthy(&json!(true)));
        assert!(is_truthy(&json!("x")));
        assert!(!is_truthy(&json!("")));
        assert!(!is_truthy(&json!(0)));
        assert!(!is_truthy(&Value::Null));
    }

    #[test]
    fn hermes_yaml_blocks_escape_the_model_and_base() {
        // A quote and a newline in either value used to close the scalar and
        // append a key to the operator's config.
        let hostile = "gpt-x\"\ninjected: true\n";
        let block = yaml::model_block(hostile, hostile);
        assert!(!block.contains("\ninjected: true"), "{block}");
        // The value stays on one line, with the newline escaped rather than
        // emitted.
        assert_eq!(block.lines().count(), 5, "{block}");
        assert!(block.contains(r#"gpt-x\"\ninjected: true\n""#), "{block}");
        // An ordinary value round-trips unchanged, so the escape is invisible
        // in the normal case.
        let block = yaml::model_block("gpt-6", "http://localhost:20129/v1");
        assert!(block.contains(r#"default: "gpt-6""#), "{block}");
        assert!(
            block.contains(r#"base_url: "http://localhost:20129/v1""#),
            "{block}"
        );
    }
}

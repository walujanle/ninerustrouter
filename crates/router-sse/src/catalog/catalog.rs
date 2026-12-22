//! Model capabilities and pricing, resolved from the committed `catalog.json`.
//!
//! `catalog.json` is generated data, so the module-scope mutation
//! (`PROVIDER_CAPABILITIES["qoder-cn"] = PROVIDER_CAPABILITIES["qoder"]`) and
//! every hand-maintained row are baked in rather than re-derived. Only the
//! resolution *logic* lives here.
//!
//! Both lookups are on the hot path of every chat request, so the tables parse
//! once into `LazyLock` and the glob patterns are compiled once into a cache —
//! `matchPattern` runs up to a hundred times per capability lookup and building
//! a `Regex` each time would be the whole cost of the request.

use std::collections::HashMap;
use std::sync::LazyLock;

use dashmap::DashMap;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

/// The committed dump.
static CATALOG_JSON: &str = include_str!("catalog.json");

/// Parsed tables, built once per process.
static CATALOG: LazyLock<CatalogFile> = LazyLock::new(|| {
    serde_json::from_str(CATALOG_JSON).expect("catalog.json is generated and must parse")
});

/// Compiled `matchPattern` regexes, keyed by the pattern string.
static PATTERN_CACHE: LazyLock<DashMap<String, Regex>> = LazyLock::new(DashMap::new);

/// One resolved capability set. Field order matches `DEFAULT_CAPABILITIES` so the
/// JSON projection the dashboard reads stays stable.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub vision: bool,
    pub pdf: bool,
    pub audio_input: bool,
    pub video_input: bool,
    pub image_output: bool,
    pub audio_output: bool,
    pub search: bool,
    pub tools: bool,
    pub reasoning: bool,
    /// `null` means "derive from the transport format".
    pub thinking_format: Option<String>,
    pub thinking_can_disable: bool,
    pub thinking_range: Option<ThinkingRange>,
    /// zai format only: the model accepts a `reasoning_effort` level.
    pub thinking_effort_supported: bool,
    pub context_window: i64,
    pub max_output: i64,
    /// The exact effort set the endpoint accepts, when the table declares one.
    /// Read through [`get_thinking_levels`], which also applies the pattern and
    /// format defaults, so the raw row stays out of the JSON projection.
    #[serde(default, skip_serializing)]
    pub thinking_levels: Option<Vec<String>>,
}

/// `thinkingRange`: `{ min, max }` for budget formats.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ThinkingRange {
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// A partial capability row. Every table entry is a delta over
/// `DEFAULT_CAPABILITIES`, so absent fields must fall through, not reset.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapsPatch {
    vision: Option<bool>,
    pdf: Option<bool>,
    audio_input: Option<bool>,
    video_input: Option<bool>,
    image_output: Option<bool>,
    audio_output: Option<bool>,
    search: Option<bool>,
    tools: Option<bool>,
    reasoning: Option<bool>,
    thinking_format: Option<String>,
    thinking_can_disable: Option<bool>,
    thinking_range: Option<ThinkingRange>,
    thinking_effort_supported: Option<bool>,
    context_window: Option<i64>,
    max_output: Option<i64>,
    thinking_levels: Option<Vec<String>>,
}

impl CapsPatch {
    /// `{ ...DEFAULT_CAPABILITIES, ...patch }`.
    fn apply(&self, base: &Capabilities) -> Capabilities {
        Capabilities {
            vision: self.vision.unwrap_or(base.vision),
            pdf: self.pdf.unwrap_or(base.pdf),
            audio_input: self.audio_input.unwrap_or(base.audio_input),
            video_input: self.video_input.unwrap_or(base.video_input),
            image_output: self.image_output.unwrap_or(base.image_output),
            audio_output: self.audio_output.unwrap_or(base.audio_output),
            search: self.search.unwrap_or(base.search),
            tools: self.tools.unwrap_or(base.tools),
            reasoning: self.reasoning.unwrap_or(base.reasoning),
            thinking_format: self
                .thinking_format
                .clone()
                .or_else(|| base.thinking_format.clone()),
            thinking_can_disable: self
                .thinking_can_disable
                .unwrap_or(base.thinking_can_disable),
            thinking_range: self
                .thinking_range
                .clone()
                .or_else(|| base.thinking_range.clone()),
            thinking_effort_supported: self
                .thinking_effort_supported
                .unwrap_or(base.thinking_effort_supported),
            context_window: self.context_window.unwrap_or(base.context_window),
            max_output: self.max_output.unwrap_or(base.max_output),
            thinking_levels: self
                .thinking_levels
                .clone()
                .or_else(|| base.thinking_levels.clone()),
        }
    }
}

/// Per-1M-token rates. `input`/`output` are always present; the rest are
/// provider-specific and the cost math tests for them.
///
/// `Serialize` is for `/api/pricing`'s defaults projection only: absent fields
/// must vanish, not become `null`, so `skip_serializing_if` is right here even
/// though it is wrong for the DB rows.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct Pricing {
    pub input: f64,
    pub output: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_creation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_context: Option<LongContextPricing>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct LongContextPricing {
    pub threshold: f64,
    #[serde(flatten)]
    pub rates: Box<Pricing>,
}

/// `{ pattern, caps }` from `PATTERN_CAPABILITIES`.
#[derive(Debug, Deserialize)]
struct PatternCap {
    pattern: String,
    caps: CapsPatch,
}

/// `{ pattern, pricing }` from `PATTERN_PRICING`.
#[derive(Debug, Deserialize)]
struct PatternPrice {
    pattern: String,
    pricing: Pricing,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogFile {
    default_capabilities: Capabilities,
    model_capabilities: HashMap<String, CapsPatch>,
    provider_capabilities: HashMap<String, HashMap<String, CapsPatch>>,
    pattern_capabilities: Vec<PatternCap>,
    model_pricing: HashMap<String, Pricing>,
    provider_pricing: HashMap<String, HashMap<String, Pricing>>,
    pattern_pricing: Vec<PatternPrice>,
}

/// `matchPattern(pattern, model)`: glob where `*` is the only wildcard, anchored
/// and case-insensitive.
///
/// The matcher builds `^` + each literal segment escaped + `.*` between them +
/// `$`. `regex::escape` is stricter than the class escape this needs but escapes
/// the same characters for these patterns, which contain no regex
/// metacharacters of their own.
pub fn match_pattern(pattern: &str, model: &str) -> bool {
    if let Some(re) = PATTERN_CACHE.get(pattern) {
        return re.is_match(model);
    }
    let mut src = String::with_capacity(pattern.len() + 8);
    src.push_str("(?i)^");
    for (i, segment) in pattern.split('*').enumerate() {
        if i > 0 {
            src.push_str(".*");
        }
        src.push_str(&regex::escape(segment));
    }
    src.push('$');
    // A malformed pattern cannot come from the generated table; treat it as a
    // non-match rather than panicking mid-request.
    let Ok(re) = Regex::new(&src) else {
        return false;
    };
    let matched = re.is_match(model);
    PATTERN_CACHE.insert(pattern.to_string(), re);
    matched
}

/// `looksLikeVisionModel(modelId)`: name signal only, never turns vision off.
pub fn looks_like_vision_model(model_id: &str) -> bool {
    if model_id.is_empty() {
        return false;
    }
    let id = model_id.to_lowercase();
    if NOT_VISION.is_match(&id) {
        return false;
    }
    VISION_NAME.is_match(&id)
}

/// `NOT_VISION` — image/video generation and non-chat models carry the same
/// words but take no image input.
static NOT_VISION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(^|[-_/:.])(image|img)([-_/:.]|$)|stable-image|gen[0-9]_image|nanobanana|imagine|t2v|i2v|flux|dall|sdxl|diffusion|embed|rerank|guard|moderation|tts|stt|whisper|voice|speech|audio",
    )
    .expect("static pattern")
});

/// `VISION_NAME`.
static VISION_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(^|[-_/:.])(vision|vl|vlm|multimodal|omni|visual)([-_/:.]|$)|[0-9]\.[0-9]+v([-_/:.]|$)|(^|[-_/:.])(llava|pixtral|internvl|cogvlm|minicpm-v|moondream|idefics|fuyu)",
    )
    .expect("static pattern")
});

/// `COMMANDCODE_TEXT_ONLY`.
const COMMANDCODE_TEXT_ONLY: [&str; 22] = [
    "deepseek/deepseek-v4-pro",
    "deepseek/deepseek-v4-flash",
    "deepseek/deepseek-v4-flash-fast",
    "zai-org/glm-5.3",
    "zai-org/glm-5.2",
    "zai-org/glm-5.2-fast",
    "zai-org/glm-5.1",
    "zai-org/glm-5",
    "minimaxai/minimax-m2.7",
    "minimax/minimax-m2.7-free",
    "minimaxai/minimax-m2.5",
    "xiaomi/mimo-v2.5-pro",
    "qwen/qwen3.6-max-preview",
    "qwen/qwen3.7-max",
    "meituan/longcat-2.0:free",
    "stepfun/step-3.5-flash",
    "tencent/hy4-preview",
    "tencent/hy3",
    "tencent/hy3-paid",
    "nvidia/nemotron-3-ultra-550b-a55b",
    "inclusionai/ling-3.0-flash-free",
    "inclusionai/ling-3.0-flash-sante:free",
];

/// `isCommandCodeTextOnly(model)`.
fn is_commandcode_text_only(model: &str) -> bool {
    let key = model.to_lowercase();
    if COMMANDCODE_TEXT_ONLY.contains(&key.as_str()) {
        return true;
    }
    COMMANDCODE_TEXT_ONLY.iter().any(|id| {
        let base = id.rsplit('/').next().unwrap_or(id);
        key == base || key.ends_with(&format!("/{base}"))
    })
}

/// Resolved capability sets, keyed by `(provider, model)`.
///
/// A model that misses both exact tables falls through every glob in
/// `patternCapabilities`, and the chat pipeline resolves capabilities several
/// times per request (`chat_core`, `thinking`, the capacity adapter, the combo
/// aggregator). Measured at ~16 µs per lookup for an id the tables do not name,
/// against ~0.1 µs for one they do, so the scan is the largest cost left on the
/// request path.
///
/// The hand tables are a `LazyLock` parse of a committed file and never change,
/// so the only input that can alter a result is the installed [`CatalogSource`].
/// [`SOURCE_GEN`] bumps on every install and the cache drops its contents on the
/// next lookup, which keeps a detached source's answers from outliving it.
static CAPS_CACHE: LazyLock<std::sync::RwLock<CapsCache>> = LazyLock::new(Default::default);

/// Bumped whenever the installed catalog source changes.
static SOURCE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Entries kept before the cache is dropped wholesale.
///
/// Model ids come from the client, so the map needs a ceiling. A real
/// deployment resolves a handful of ids; clearing at the cap costs one scan per
/// entry and keeps a hostile client from growing the map without bound. An LRU
/// would buy nothing here: the working set is tiny and the miss path is one
/// regex walk.
const MAX_CAPS_CACHE: usize = 512;

#[derive(Default)]
struct CapsCache {
    /// The [`SOURCE_GEN`] the entries were computed under.
    generation: u64,
    entries: HashMap<ModelKey, Capabilities>,
}

/// The cached result for `(provider, model)`, if one was computed under the
/// current source.
fn cached_capabilities(
    generation: u64,
    provider: Option<&str>,
    model: &str,
) -> Option<Capabilities> {
    let cache = CAPS_CACHE.read().ok()?;
    if cache.generation != generation {
        return None;
    }
    cache
        .entries
        .get(&(provider.map(str::to_string), model.to_string()))
        .cloned()
}

fn store_capabilities(generation: u64, provider: Option<&str>, model: &str, caps: &Capabilities) {
    let Ok(mut cache) = CAPS_CACHE.write() else {
        return;
    };
    // Only ever move the stored generation forward. A lookup that started
    // before an install can reach this after it, and writing its own older
    // generation back would make every entry computed under the new source
    // look stale — and, worse, would let a result computed under the old
    // source be served again.
    if SOURCE_GEN.load(std::sync::atomic::Ordering::Relaxed) != generation {
        return;
    }
    if cache.generation != generation {
        cache.entries.clear();
        cache.generation = generation;
    }
    if cache.entries.len() >= MAX_CAPS_CACHE {
        cache.entries.clear();
    }
    cache.entries.insert(
        (provider.map(str::to_string), model.to_string()),
        caps.clone(),
    );
}

/// `getCapabilitiesForModel(provider, model)`: the 4-step fallback chain, each
/// result merged over `DEFAULT_CAPABILITIES`.
///
/// Memoised; [`compute_capabilities`] is the resolution itself.
pub fn get_capabilities_for_model(provider: Option<&str>, model: &str) -> Capabilities {
    if model.is_empty() {
        return CATALOG.default_capabilities.clone();
    }
    let generation = SOURCE_GEN.load(std::sync::atomic::Ordering::Relaxed);
    if let Some(hit) = cached_capabilities(generation, provider, model) {
        return hit;
    }
    let mut caps = compute_capabilities(provider, model, true);
    use crate::services::model_catalog_sync::{OPENCODE, opencode_models};
    if provider.is_some_and(|id| id == OPENCODE || id == "oc")
        && let Some(models) = opencode_models()
        && let Some(live) = models.get(model)
    {
        caps.context_window = live.context_window.unwrap_or(caps.context_window);
        caps.max_output = live.max_output.unwrap_or(caps.max_output);
        caps.tools |= live.tools;
        if live.reasoning && !caps.reasoning {
            caps.reasoning = true;
            caps.thinking_format = Some("openai".into());
        }
    }
    store_capabilities(generation, provider, model, &caps);
    caps
}

/// Declared custom-model capabilities can enable features without changing limits.
pub fn apply_declared_model_caps(
    mut caps: Capabilities,
    models: &[Value],
    provider: &str,
    alias: &str,
    model: &str,
) -> Capabilities {
    for entry in models {
        if entry["id"].as_str() == Some(model)
            && entry["type"]
                .as_str()
                .is_none_or(|kind| matches!(kind, "llm" | "imageToText"))
            && entry["providerAlias"]
                .as_str()
                .is_some_and(|id| id == provider || id == alias)
        {
            caps.vision |= entry["caps"]["vision"] == true;
            caps.reasoning |= entry["caps"]["reasoning"] == true;
        }
    }
    caps
}

/// `comboSeatLimits(combo, combosByName)`: the smallest window and the smallest
/// output any seat can promise, expanded through nested combo names with a
/// cycle guard.
///
/// Distinct from [`aggregate_combo_capabilities`], which takes the *max* output:
/// a combo entry publishes what it can always deliver, and output is a promise
/// like the window. A no-slash seat that names another combo is expanded rather
/// than resolved as a literal model, or it would publish the 200k floor.
pub fn combo_seat_limits(
    name: Option<&str>,
    models: &[String],
    combo_lookup: impl Fn(&str) -> Option<Vec<String>>,
) -> (Option<i64>, Option<i64>) {
    combo_seat_limits_at(
        name,
        models,
        &combo_lookup,
        &mut std::collections::HashSet::new(),
    )
}

fn combo_seat_limits_at(
    name: Option<&str>,
    models: &[String],
    combo_lookup: &impl Fn(&str) -> Option<Vec<String>>,
    visiting: &mut std::collections::HashSet<String>,
) -> (Option<i64>, Option<i64>) {
    if let Some(name) = name
        && !visiting.insert(name.to_string())
    {
        return (None, None);
    }

    let mut window: Option<i64> = None;
    let mut output: Option<i64> = None;
    let mut offer = |w: Option<i64>, o: Option<i64>| {
        if let Some(v) = w {
            window = Some(window.map_or(v, |c| c.min(v)));
        }
        if let Some(v) = o {
            output = Some(output.map_or(v, |c| c.min(v)));
        }
    };

    for seat in models {
        match seat.split_once('/') {
            Some((alias, rest)) if !alias.is_empty() => {
                let caps = get_capabilities_for_model(
                    Some(crate::providers::registry::registry().resolve_alias(alias)),
                    &crate::thinking::strip_thinking_suffix(rest),
                );
                offer(Some(caps.context_window), Some(caps.max_output));
            }
            _ => match combo_lookup(seat) {
                Some(nested) => {
                    let (w, o) = combo_seat_limits_at(Some(seat), &nested, combo_lookup, visiting);
                    offer(w, o);
                }
                None => {
                    let caps = get_capabilities_for_model(None, seat);
                    offer(Some(caps.context_window), Some(caps.max_output));
                }
            },
        }
    }

    if let Some(name) = name {
        visiting.remove(name);
    }
    (window, output)
}

/// The hand tables' answer, with the synced catalog ignored and nothing
/// memoised.
///
/// The sync uses this to work out its deltas: it needs "what the committed
/// tables say" as the baseline, not "what they say once last sync's file is
/// layered on". Doing that by detaching the process-wide source would leave
/// every concurrent request resolving against the hand tables for the length of
/// the walk, so the baseline is computed here instead.
pub fn capabilities_without_catalog_source(provider: Option<&str>, model: &str) -> Capabilities {
    if model.is_empty() {
        return CATALOG.default_capabilities.clone();
    }
    compute_capabilities(provider, model, false)
}

fn compute_capabilities(provider: Option<&str>, model: &str, use_source: bool) -> Capabilities {
    let default = &CATALOG.default_capabilities;
    // The tables are keyed by provider id, while combo seats and the picker
    // name a provider by its alias (`cbai`, `bzl`, `ocg`).
    let provider = provider.map(|p| crate::providers::registry::registry().resolve_alias(p));

    let base_model = model.rsplit('/').next().unwrap_or(model);

    // CommandCode's wire is /alpha/generate for every model, so family patterns
    // (deepseek-v4 -> thinkingFormat:deepseek, vision:false) must not win here.
    if provider == Some("commandcode") || provider == Some("cmc") {
        if let Some(provider_caps) = CATALOG.provider_capabilities.get("commandcode") {
            if let Some(p) = provider_caps.get(model) {
                return p.apply(default);
            }
            if let Some(p) = provider_caps.get(base_model) {
                return p.apply(default);
            }
        }
        let mut caps = default.clone();
        caps.reasoning = true;
        caps.thinking_format = Some("commandcode".to_string());
        caps.thinking_effort_supported = true;
        caps.vision = !is_commandcode_text_only(model);
        caps.context_window = 1_000_000;
        caps.max_output = 200_000;
        return caps;
    }

    // 1. Provider-specific override, the vendor's live numbers ahead of the
    // committed snapshot.
    if use_source
        && provider == Some(CODEBUDDY)
        && let Some(live) = live_codebuddy_caps(base_model)
    {
        return live.apply(default);
    }
    if let Some(provider) = provider
        && let Some(provider_caps) = CATALOG.provider_capabilities.get(provider)
    {
        if let Some(p) = provider_caps.get(model) {
            return p.apply(default);
        }
        if let Some(p) = provider_caps.get(base_model) {
            return p.apply(default);
        }
    }

    // 2. Canonical exact id
    if let Some(p) = CATALOG.model_capabilities.get(base_model) {
        return p.apply(default);
    }
    if let Some(p) = CATALOG.model_capabilities.get(model) {
        return p.apply(default);
    }

    // 3. Pattern match, first hit wins. A display-style id ("DeepSeek V4 Pro")
    // is tried with its separators folded to the hyphens the patterns use.
    let hyphenated = base_model
        .contains([' ', '_', '\t'])
        .then(|| SEPARATORS.replace_all(base_model, "-"));
    for entry in &CATALOG.pattern_capabilities {
        if match_pattern(&entry.pattern, base_model)
            || match_pattern(&entry.pattern, model)
            || hyphenated
                .as_deref()
                .is_some_and(|id| match_pattern(&entry.pattern, id))
        {
            return refine(Some(&entry.caps), provider, model, use_source);
        }
    }

    // 4. Floor
    refine(None, provider, model, use_source)
}

const CODEBUDDY: &str = "codebuddy-intl";

/// CodeBuddy's capability rows as its config endpoint last published them, keyed
/// by model id and alias. Empty until the first sync, or a saved one, lands.
static LIVE_CODEBUDDY: LazyLock<std::sync::RwLock<HashMap<String, CapsPatch>>> =
    LazyLock::new(Default::default);

fn live_codebuddy_caps(model: &str) -> Option<CapsPatch> {
    let model = crate::thinking::strip_thinking_suffix(model);
    LIVE_CODEBUDDY.read().ok()?.get(&model).cloned()
}

/// Replace the live CodeBuddy rows. An unreadable row is dropped, so its model
/// keeps the committed numbers.
pub fn set_live_codebuddy_caps(rows: impl Iterator<Item = (String, Value)>) {
    let rows = rows
        .filter_map(|(id, caps)| Some((id, serde_json::from_value(caps).ok()?)))
        .collect();
    if let Ok(mut live) = LIVE_CODEBUDDY.write() {
        *live = rows;
    }
    invalidate_catalog();
}

/// Held by the tests that bump the process-wide generation or need it to stand
/// still.
#[cfg(test)]
pub(crate) static GENERATION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs of the separators a display-style model id uses in place of `-`.
static SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s_]+").expect("static pattern"));

/// Access to the models.dev snapshot installed by the catalog sync service.
pub struct CatalogSource {
    pub get_modalities: fn(&str, &str) -> Option<Value>,
    pub get_limits: fn(&str, &str) -> Option<Value>,
}

static CATALOG_SOURCE: LazyLock<std::sync::RwLock<Option<CatalogSource>>> =
    LazyLock::new(|| std::sync::RwLock::new(None));

/// Install or detach the snapshot reader and invalidate previously resolved capabilities.
pub fn set_catalog_source(source: Option<CatalogSource>) {
    if let Ok(mut slot) = CATALOG_SOURCE.write() {
        *slot = source;
    }
    // Every resolved capability set may have consulted the old source.
    SOURCE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// `invalidateCatalog()`: drop the memoised capability sets.
///
/// Call after publishing a new snapshot so cached results cannot outlive it.
pub fn invalidate_catalog() {
    SOURCE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// `MODALITY_KEYS`: the keys the synced catalog may positively turn on.
const MODALITY_KEYS: [&str; 4] = ["vision", "pdf", "audioInput", "videoInput"];

/// `refine(base, provider, model)`: the synced catalog then the name heuristic.
/// Strictly additive — a capability already true stays true, and a false one
/// only flips when the outside source positively declares support.
fn refine(
    base: Option<&CapsPatch>,
    provider: Option<&str>,
    model: &str,
    use_source: bool,
) -> Capabilities {
    let mut result = match base {
        Some(p) => p.apply(&CATALOG.default_capabilities),
        None => CATALOG.default_capabilities.clone(),
    };

    let source = use_source
        .then(|| {
            CATALOG_SOURCE
                .read()
                .ok()
                .and_then(|s| s.as_ref().map(|s| (s.get_modalities, s.get_limits)))
        })
        .flatten();
    if let Some((get_modalities, get_limits)) = source
        && let Some(provider) = provider
    {
        if let Some(modalities) = get_modalities(provider, model)
            && let Some(map) = modalities.as_object()
        {
            for key in MODALITY_KEYS {
                if map.get(key) == Some(&Value::Bool(true)) {
                    match key {
                        "vision" => result.vision = true,
                        "pdf" => result.pdf = true,
                        "audioInput" => result.audio_input = true,
                        "videoInput" => result.video_input = true,
                        _ => {}
                    }
                }
            }
        }
        if let Some(limits) = get_limits(provider, model) {
            if let Some(c) = limits.get("contextWindow").and_then(Value::as_i64)
                && c > 0
            {
                result.context_window = c;
            }
            if let Some(o) = limits.get("maxOutput").and_then(Value::as_i64)
                && o > 0
            {
                result.max_output = o;
            }
        }
    }

    if !result.vision && looks_like_vision_model(model) {
        result.vision = true;
    }
    result
}

/// `SERVICE_KIND_CAPABILITIES`: the dashboard's typed model kinds mapped onto
/// runtime input/output capabilities. `null` for a kind with no override (e.g.
/// `llm`).
pub fn capabilities_from_service_kind(kind: &str) -> Option<Value> {
    Some(match kind {
        "imageToText" => serde_json::json!({ "vision": true }),
        "image" => serde_json::json!({ "imageOutput": true }),
        "stt" => serde_json::json!({ "audioInput": true }),
        "tts" => serde_json::json!({ "audioOutput": true }),
        "embedding" => serde_json::json!({ "tools": false }),
        _ => return None,
    })
}

/// `aggregateComboCapabilities(comboModels, comboLookup, _depth)`: OR the input
/// capabilities, `every` for `tools`, `first` for the thinking fields, `min`
/// window and `max` output.
///
/// A fresh object is built here rather than merging full capability sets, so
/// `thinkingEffortSupported` is deliberately absent from the result — that shape
/// is the point of this function. A bare name that exists in `combo_lookup` is a
/// nested combo and recurses, with a depth guard.
pub fn aggregate_combo_capabilities(
    combo_models: &[String],
    combo_lookup: impl Fn(&str) -> Option<Vec<String>>,
) -> Option<Value> {
    aggregate_combo_capabilities_at(combo_models, &combo_lookup, 0)
}

fn aggregate_combo_capabilities_at(
    combo_models: &[String],
    combo_lookup: &impl Fn(&str) -> Option<Vec<String>>,
    depth: usize,
) -> Option<Value> {
    if combo_models.is_empty() || depth > 6 {
        return None;
    }

    let mut caps: Vec<Capabilities> = Vec::with_capacity(combo_models.len());
    for full_id in combo_models {
        if !full_id.contains('/')
            && let Some(nested) = combo_lookup(full_id)
        {
            // A nested combo that aggregates to nothing falls back to its own
            // name as a model id.
            let resolved = aggregate_combo_capabilities_at(&nested, combo_lookup, depth + 1)
                .map(capabilities_from_value)
                .unwrap_or_else(|| get_capabilities_for_model(None, full_id));
            caps.push(resolved);
            continue;
        }
        let (provider, model) = match full_id.split_once('/') {
            // A seat may carry a `(level)` suffix — a picker spelling, not part
            // of the id — and an alias rather than a provider id. Both have to
            // be normalised or the provider-scoped entry misses and the seat
            // falls through to the floor.
            Some((p, m)) => (
                Some(crate::providers::registry::registry().resolve_alias(p)),
                crate::thinking::strip_thinking_suffix(m),
            ),
            None => (None, full_id.to_string()),
        };
        caps.push(get_capabilities_for_model(provider, &model));
    }

    let first = caps.first()?;
    Some(serde_json::json!({
        "vision": caps.iter().any(|c| c.vision),
        "pdf": caps.iter().any(|c| c.pdf),
        "audioInput": caps.iter().any(|c| c.audio_input),
        "videoInput": caps.iter().any(|c| c.video_input),
        "imageOutput": caps.iter().any(|c| c.image_output),
        "audioOutput": caps.iter().any(|c| c.audio_output),
        "search": caps.iter().any(|c| c.search),
        "tools": caps.iter().all(|c| c.tools),
        "reasoning": first.reasoning,
        "thinkingFormat": first.thinking_format,
        "thinkingCanDisable": first.thinking_can_disable,
        "thinkingRange": first.thinking_range,
        "contextWindow": caps.iter().map(|c| c.context_window).min(),
        "maxOutput": caps.iter().map(|c| c.max_output).max(),
    }))
}

/// A capability object (as produced by [`aggregate_combo_capabilities`]) back
/// into a typed set, for the nested-combo recursion.
fn capabilities_from_value(value: Value) -> Capabilities {
    let mut base = CATALOG.default_capabilities.clone();
    let get = |key: &str| value.get(key);
    if let Some(v) = get("vision").and_then(Value::as_bool) {
        base.vision = v;
    }
    if let Some(v) = get("pdf").and_then(Value::as_bool) {
        base.pdf = v;
    }
    if let Some(v) = get("audioInput").and_then(Value::as_bool) {
        base.audio_input = v;
    }
    if let Some(v) = get("videoInput").and_then(Value::as_bool) {
        base.video_input = v;
    }
    if let Some(v) = get("imageOutput").and_then(Value::as_bool) {
        base.image_output = v;
    }
    if let Some(v) = get("audioOutput").and_then(Value::as_bool) {
        base.audio_output = v;
    }
    if let Some(v) = get("search").and_then(Value::as_bool) {
        base.search = v;
    }
    if let Some(v) = get("tools").and_then(Value::as_bool) {
        base.tools = v;
    }
    if let Some(v) = get("reasoning").and_then(Value::as_bool) {
        base.reasoning = v;
    }
    base.thinking_format = get("thinkingFormat")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(v) = get("thinkingCanDisable").and_then(Value::as_bool) {
        base.thinking_can_disable = v;
    }
    if let Some(v) = get("contextWindow").and_then(Value::as_i64) {
        base.context_window = v;
    }
    if let Some(v) = get("maxOutput").and_then(Value::as_i64) {
        base.max_output = v;
    }
    base
}

/// `getPricingForModel(provider, model)`: provider override, canonical id, then
/// the pattern table.
pub fn get_pricing_for_model(provider: Option<&str>, model: &str) -> Option<&'static Pricing> {
    if model.is_empty() {
        return None;
    }
    // Memoised for the same reason as the capability table: a model the exact
    // tables do not name walks every pricing glob. The pricing tables come only
    // from the committed file, so unlike capabilities there is no source
    // generation to invalidate against.
    if let Some(hit) = PRICING_CACHE.read().ok().and_then(|c| {
        c.get(&(provider.map(str::to_string), model.to_string()))
            .copied()
    }) {
        return hit;
    }
    let found = resolve_pricing(provider, model);
    if let Ok(mut cache) = PRICING_CACHE.write() {
        if cache.len() >= MAX_CAPS_CACHE {
            cache.clear();
        }
        cache.insert((provider.map(str::to_string), model.to_string()), found);
    }
    found
}

/// A `(provider, model)` pair as the caches key it.
type ModelKey = (Option<String>, String);

/// Memoised [`ModelKey`] to pricing. Holds `None` too, so a model with no rate
/// is not re-scanned on every request.
static PRICING_CACHE: LazyLock<std::sync::RwLock<HashMap<ModelKey, Option<&'static Pricing>>>> =
    LazyLock::new(Default::default);

fn resolve_pricing(provider: Option<&str>, model: &str) -> Option<&'static Pricing> {
    let provider = provider.map(|p| crate::providers::registry::registry().resolve_alias(p));
    if let Some(provider) = provider
        && let Some(p) = CATALOG
            .provider_pricing
            .get(provider)
            .and_then(|m| m.get(model))
    {
        return Some(p);
    }

    let base_model = model.rsplit('/').next().unwrap_or(model);
    if let Some(p) = CATALOG.model_pricing.get(base_model) {
        return Some(p);
    }
    if let Some(p) = CATALOG.model_pricing.get(model) {
        return Some(p);
    }
    if provider == Some("codex")
        && let Some(p) = base_model
            .strip_suffix("[1m]")
            .and_then(|id| CATALOG.model_pricing.get(id))
    {
        return Some(p);
    }

    CATALOG
        .pattern_pricing
        .iter()
        .find(|entry| {
            match_pattern(&entry.pattern, base_model) || match_pattern(&entry.pattern, model)
        })
        .map(|entry| &entry.pricing)
}

/// `getDefaultPricing()`: `PROVIDER_PRICING` as the dashboard reads it — a map
/// of provider id to model id to rate table. `provider_pricing` is a private
/// field, so this is the only way the `/api/pricing` GET can reach the built-in
/// table it merges user overrides onto.
pub fn default_pricing() -> Value {
    let mut out = Map::new();
    for (provider, models) in &CATALOG.provider_pricing {
        let mut entry = Map::new();
        for (model, pricing) in models {
            entry.insert(
                model.clone(),
                serde_json::to_value(pricing).unwrap_or(Value::Null),
            );
        }
        out.insert(provider.clone(), Value::Object(entry));
    }
    Value::Object(out)
}

/// `getThinkingLevels`'s capability half: reasoning is off for a model whose
/// capabilities say so.
pub fn supports_reasoning(provider: Option<&str>, model: &str) -> bool {
    get_capabilities_for_model(provider, model).reasoning
}

/// `FORMAT_LEVELS[thinkingFormat] || L.base`.
fn format_levels(thinking_format: Option<&str>) -> &'static [&'static str] {
    const BASE: &[&str] = &["none", "low", "medium", "high"];
    const ON_OFF: &[&str] = &["none", "thinking"];
    const OPENAI: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh"];
    const LEVEL_MAX: &[&str] = &["none", "low", "medium", "high", "max"];
    const BUDGET_X: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];
    const GEMINI: &[&str] = &["minimal", "low", "medium", "high"];
    const HI_MAX: &[&str] = &["none", "high", "max"];
    const COMMANDCODE: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];

    match thinking_format {
        Some("openai") => OPENAI,
        Some("claude-adaptive") => LEVEL_MAX,
        Some("claude-budget") => BUDGET_X,
        Some("gemini-level") => GEMINI,
        Some("gemini-budget") => BASE,
        Some("zai") => ON_OFF,
        Some("qwen") => BASE,
        Some("kimi") => LEVEL_MAX,
        Some("deepseek") => HI_MAX,
        Some("commandcode") => COMMANDCODE,
        Some("minimax") => ON_OFF,
        Some("hunyuan") => BASE,
        Some("step") => BASE,
        _ => BASE,
    }
}

/// Muse Ember's levels, identical on every lane that serves it.
const MUSE_EMBER_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// `CODEX_GPT_5_6_LEVELS`.
const CODEX_GPT_5_6_LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// One `PATTERN_THINKING` row: provider, model glob, and the levels it yields.
type ThinkingPattern = (Option<&'static str>, &'static str, &'static [&'static str]);

/// `PATTERN_THINKING`: per-model level overrides, first match wins. The `levels`
/// slice is static, so a `&[&str]` (with the `ultra` variants pre-built) works.
static PATTERN_THINKING: LazyLock<Vec<ThinkingPattern>> = LazyLock::new(|| {
    vec![
        (Some("codex"), "*gpt-6*", CODEX_GPT_5_6_LEVELS),
        (
            Some("codex"),
            "*gpt-5.6-sol*",
            &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
        ),
        (
            Some("codex"),
            "*gpt-5.6-terra*",
            &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
        ),
        (Some("codex"), "*gpt-5.6-luna*", CODEX_GPT_5_6_LEVELS),
        (
            None,
            "*gemini-helium*",
            &["minimal", "low", "medium", "high", "xhigh"],
        ),
        (None, "*gemini-4-neon*", &["low", "medium", "high", "xhigh"]),
        (
            None,
            "*gemini-4-hydrogen*",
            &["low", "medium", "high", "xhigh"],
        ),
        // The rest of Gemini 4 rejects "minimal" with a 400.
        (None, "*gemini-4*", &["low", "medium", "high"]),
        // Codex cannot disable thinking.
        (None, "*codex*", &["low", "medium", "high", "xhigh"]),
        (
            None,
            "*mimo*v2.6*",
            &["none", "low", "medium", "high", "xhigh"],
        ),
        (None, "*muse-ember*", MUSE_EMBER_LEVELS),
        // DeepSeek v4.*: "none" on the anthropic route is a 400 (disable instead).
        (
            None,
            "*deepseek-v4.*",
            &["none", "low", "medium", "high", "xhigh", "max"],
        ),
        (
            Some("codebuddy-intl"),
            "deepseek-v4*",
            &["low", "high", "xhigh"],
        ),
    ]
});

/// `getThinkingLevels(provider, model)`: the valid level set for the UI picker,
/// or `None` when the model cannot reason. A model that cannot disable thinking
/// drops `"none"` from its set.
///
/// A declared set wins over the pattern table: Codex declares it on the registry
/// row, every other provider in its capability row.
pub fn get_thinking_levels(provider: Option<&str>, model: &str) -> Option<Vec<String>> {
    let provider = provider.map(|p| crate::providers::registry::registry().resolve_alias(p));
    let caps = get_capabilities_for_model(provider, model);
    if !caps.reasoning {
        return None;
    }
    let declared = if provider == Some("codex") {
        codex_model_levels(&crate::thinking::strip_thinking_suffix(model))
    } else {
        caps.thinking_levels.clone()
    };
    let hit = PATTERN_THINKING.iter().find(|(p, pattern, _)| {
        p.is_none_or(|p| Some(p) == provider) && match_pattern(pattern, model)
    });
    let mut levels = declared.unwrap_or_else(|| {
        hit.map(|(_, _, levels)| *levels)
            .unwrap_or_else(|| format_levels(caps.thinking_format.as_deref()))
            .iter()
            .map(|level| (*level).to_string())
            .collect()
    });
    if !caps.thinking_can_disable {
        levels.retain(|l| l != "none");
    }
    Some(levels)
}

/// `thinkingLevels` off a Codex registry row.
fn codex_model_levels(model: &str) -> Option<Vec<String>> {
    crate::providers::registry::registry()
        .get("codex")?
        .models
        .as_ref()?
        .iter()
        .find(|entry| entry.id == model)?
        .extra
        .get("thinkingLevels")?
        .as_array()
        .map(|levels| {
            levels
                .iter()
                .filter_map(|level| level.as_str().map(str::to_string))
                .collect()
        })
}

/// `calculateCostFromTokens(tokens, pricing)`: `prompt_tokens` is
/// cache-inclusive, so cached and cache-creation counts are subtracted before
/// charging the input rate.
pub fn calculate_cost_from_tokens(tokens: &serde_json::Value, pricing: &Pricing) -> f64 {
    let num = |v: &serde_json::Value, key: &str| {
        v.get(key)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
    };
    let input_tokens = {
        let v = num(tokens, "prompt_tokens");
        if v != 0.0 {
            v
        } else {
            num(tokens, "input_tokens")
        }
    };
    let pricing = pricing
        .long_context
        .as_ref()
        .filter(|tier| input_tokens > tier.threshold)
        .map_or(pricing, |tier| &tier.rates);
    let cached_tokens = {
        let v = num(tokens, "cached_tokens");
        if v != 0.0 {
            v
        } else {
            num(tokens, "cache_read_input_tokens")
        }
    };
    let cache_creation_tokens = num(tokens, "cache_creation_input_tokens");
    let non_cached_input = (input_tokens - cached_tokens - cache_creation_tokens).max(0.0);

    let mut cost = non_cached_input * (pricing.input / 1_000_000.0);
    if cached_tokens > 0.0 {
        cost += cached_tokens * (pricing.cached.unwrap_or(pricing.input) / 1_000_000.0);
    }
    let output_tokens = {
        let v = num(tokens, "completion_tokens");
        if v != 0.0 {
            v
        } else {
            num(tokens, "output_tokens")
        }
    };
    cost += output_tokens * (pricing.output / 1_000_000.0);
    let reasoning_tokens = num(tokens, "reasoning_tokens");
    if reasoning_tokens > 0.0 {
        cost += reasoning_tokens * (pricing.reasoning.unwrap_or(pricing.output) / 1_000_000.0);
    }
    if cache_creation_tokens > 0.0 {
        cost +=
            cache_creation_tokens * (pricing.cache_creation.unwrap_or(pricing.input) / 1_000_000.0);
    }
    cost
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_levels_and_provider_aliases_reach_the_picker() {
        let levels = |p: &str, m: &str| get_thinking_levels(Some(p), m).unwrap();
        assert_eq!(
            levels("codex", "gpt-6.3-astra"),
            ["low", "medium", "high", "xhigh", "max", "persistent"]
        );
        assert_eq!(levels("codebuddy-intl", "hy4std"), ["high"]);
        // The dashboard names CodeBuddy and BazaarLink by alias.
        assert_eq!(
            levels("cbai", "deepseek-v4.1-flash"),
            ["low", "high", "max"]
        );
        assert_eq!(levels("bzl", "qwen4-max"), ["none", "low", "high", "xhigh"]);
        assert_eq!(
            levels("openrouter", "meta/muse-ember-1.1"),
            ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
    }

    #[test]
    fn deepseek_v4_1_spellings_share_the_million_token_window() {
        for id in [
            "deepseek-v4-1-flash",
            "DeepSeek V4 1 Flash",
            "deepseek_v41_flash",
        ] {
            let caps = get_capabilities_for_model(None, id);
            assert!(caps.vision && caps.reasoning, "{id}");
            assert_eq!(
                (caps.context_window, caps.max_output),
                (1_000_000, 128_000),
                "{id}"
            );
        }
    }
    use serde_json::json;

    #[test]
    fn glob_matching_is_anchored_and_case_insensitive() {
        assert!(match_pattern("*claude*opus*", "claude-opus-4.8"));
        assert!(match_pattern("*gpt-5*", "GPT-5.1-codex"));
        assert!(match_pattern("hy3*", "hy3-preview"));
        // Anchored: a prefix-only match must fail.
        assert!(!match_pattern("gpt-5*", "my-gpt-5"));
        assert!(!match_pattern("*codex", "codex-high"));
        // `.` in a pattern is a literal, not "any char".
        assert!(!match_pattern("claude-opus-4.8", "claude-opus-4x8"));
    }

    #[test]
    fn vision_name_heuristic_matches_the_expected() {
        assert!(looks_like_vision_model("qwen3-vl-plus"));
        assert!(looks_like_vision_model("glm-4.6v"));
        assert!(looks_like_vision_model("deepseek-v4-flash-vision-exp"));
        // Generation and non-chat models are excluded first.
        assert!(!looks_like_vision_model("gpt-image-1"));
        assert!(!looks_like_vision_model("flux-1.1-pro"));
        assert!(!looks_like_vision_model("whisper-large-v3"));
        assert!(!looks_like_vision_model("text-embedding-3-large"));
        // The digit-v branch needs a dotted version.
        assert!(!looks_like_vision_model("gpt-4v"));
        assert!(!looks_like_vision_model("gpt-5"));
    }

    #[test]
    fn capabilities_resolve_through_each_fallback_step() {
        // 1. Provider override beats the global exact entry.
        let caps = get_capabilities_for_model(Some("opencode-go"), "glm-5.3-flash");
        assert_eq!(caps.thinking_format.as_deref(), Some("openai"));
        assert!(!caps.thinking_can_disable);

        // 2. Canonical exact entry.
        let caps = get_capabilities_for_model(None, "claude-opus-4.8");
        assert_eq!(caps.thinking_format.as_deref(), Some("claude-adaptive"));
        assert_eq!(caps.context_window, 1_000_000);

        // 3. Pattern, most specific first: haiku is budget, not adaptive.
        let caps = get_capabilities_for_model(None, "claude-haiku-4-5");
        assert_eq!(caps.thinking_format.as_deref(), Some("claude-budget"));
        assert!(caps.vision);

        // 4. Floor for an unknown id.
        let caps = get_capabilities_for_model(None, "totally-unknown-model");
        assert!(!caps.reasoning);
        assert!(caps.tools);
        assert_eq!(caps.context_window, 200_000);
    }

    #[test]
    fn vendor_prefix_is_stripped_before_the_exact_lookup() {
        let caps = get_capabilities_for_model(None, "anthropic/claude-opus-4.7");
        assert_eq!(caps.thinking_format.as_deref(), Some("claude-adaptive"));
    }

    #[test]
    fn codex_astra_variants_route_to_one_upstream_model_and_use_the_right_price() {
        let models = crate::providers::registry::registry().models_for("cx");
        for id in ["gpt-6.3-astra", "gpt-6.3-astra[1m]"] {
            assert!(models.iter().any(|model| model.id == id));
            assert_eq!(
                crate::providers::lookup::model_upstream_id("cx", id),
                "gpt-6.3-astra"
            );
            let pricing = get_pricing_for_model(Some("codex"), id).unwrap();
            let standard = calculate_cost_from_tokens(&json!({"input_tokens": 272_000}), pricing);
            let long = calculate_cost_from_tokens(&json!({"input_tokens": 300_000}), pricing);
            assert!((standard - 2.176).abs() < 1e-9);
            assert!((long - 4.8).abs() < 1e-9);
        }
    }

    #[test]
    fn commandcode_ignores_the_family_patterns() {
        // A deepseek-v4 id would normally resolve to thinkingFormat "deepseek";
        // on the commandcode wire it must stay "commandcode".
        let caps = get_capabilities_for_model(Some("commandcode"), "deepseek/deepseek-v4-pro");
        assert_eq!(caps.thinking_format.as_deref(), Some("commandcode"));
        assert!(!caps.vision, "deepseek-v4-pro is on the text-only denylist");

        let caps = get_capabilities_for_model(Some("commandcode"), "zai-org/glm-5.2");
        assert!(!caps.vision);

        // An id off the denylist defaults to vision on this wire.
        let caps = get_capabilities_for_model(Some("commandcode"), "some/new-model");
        assert!(caps.vision);
        assert_eq!(caps.context_window, 1_000_000);
        assert_eq!(caps.max_output, 200_000);
    }

    #[test]
    fn pricing_resolves_through_the_chain() {
        // Provider override (tokenrouter reseller rate).
        let p = get_pricing_for_model(Some("tokenrouter"), "anthropic/claude-opus-4.8").unwrap();
        assert_eq!(p.input, 5.0);
        assert_eq!(p.output, 25.0);

        // Canonical exact.
        let p = get_pricing_for_model(None, "gpt-4o").unwrap();
        assert_eq!(p.input, 2.50);
        assert_eq!(p.output, 10.00);

        // Pattern, specific before generic.
        let p = get_pricing_for_model(None, "claude-sonnet-9.9").unwrap();
        assert_eq!(p.input, 3.00);
        let p = get_pricing_for_model(None, "gemini-3.7-flash").unwrap();
        assert_eq!(p.input, 1.5);

        assert!(get_pricing_for_model(None, "").is_none());
    }

    #[test]
    fn cost_math_subtracts_cached_tokens_from_the_input_rate() {
        let pricing = get_pricing_for_model(None, "gpt-4o").unwrap();
        // 1M input of which 400k cached, plus 1M output.
        let tokens = json!({
            "prompt_tokens": 1_000_000,
            "cached_tokens": 400_000,
            "completion_tokens": 1_000_000,
        });
        // non-cached 600k * 2.50 + 400k * 1.25 + 1M * 10.00
        let expected = 1.5 + 0.5 + 10.0;
        assert!((calculate_cost_from_tokens(&tokens, pricing) - expected).abs() < 1e-9);
    }

    #[test]
    fn cache_creation_tokens_are_charged_at_their_own_rate() {
        // `claude-opus-4-6` prices cache-creation above plain input (6.25 vs 5).
        let pricing = get_pricing_for_model(None, "claude-opus-4-6").unwrap();
        let cache_creation = pricing.cache_creation.unwrap();
        assert_ne!(cache_creation, pricing.input);
        // 1M input of which 250k cache-creation, plus 1M output.
        let tokens = json!({
            "prompt_tokens": 1_000_000,
            "cache_creation_input_tokens": 250_000,
            "completion_tokens": 1_000_000,
        });
        let expected = 750_000.0 / 1_000_000.0 * pricing.input
            + 250_000.0 / 1_000_000.0 * cache_creation
            + pricing.output;
        let actual = calculate_cost_from_tokens(&tokens, pricing);
        assert!((actual - expected).abs() < 1e-9);
        // Without the term the 250k would be charged at the input rate, so the
        // two costs differ — that gap is the fix.
        let without_term = 1_000_000.0 / 1_000_000.0 * pricing.input + pricing.output;
        assert!((actual - without_term).abs() > 1e-9);
    }

    #[test]
    fn catalog_parses_with_the_expected_shape() {
        assert_eq!(CATALOG.model_capabilities.len(), 67);
        let caps = get_capabilities_for_model(None, "glm-5-4");
        assert!(caps.vision && caps.pdf && caps.video_input);
        assert_eq!(caps.context_window, 1_000_000);
        // `qoder-cn` left with the provider; the dump filters the
        // provider-keyed tables against the kept id set.
        assert!(!CATALOG.provider_capabilities.contains_key("qoder-cn"));
        assert!(!CATALOG.provider_capabilities.contains_key("commandcode"));
        // `poolside` left with the provider; its resold models under `nous`
        // are still priced and capped by the shared `*laguna*` patterns.
        assert!(!CATALOG.provider_capabilities.contains_key("poolside"));
    }

    #[test]
    fn nous_provider_capabilities_beat_the_shared_patterns() {
        // The shared `*laguna-s-2.1*free*` pattern says a 200k window and the
        // `openai` thinking format; the Nous provider block has to win.
        let caps = get_capabilities_for_model(Some("nous"), "poolside/laguna-s-2.1:free");
        assert_eq!(caps.thinking_format.as_deref(), Some("nous"));
        assert_eq!(caps.context_window, 262_144);
        // A step model would otherwise take the `step` thinking format.
        let caps = get_capabilities_for_model(Some("nous"), "stepfun/step-5-preview:free");
        assert_eq!(caps.thinking_format.as_deref(), Some("nous"));
        assert!(caps.vision);
    }

    #[test]
    fn claude_models_report_pdf_input() {
        assert!(get_capabilities_for_model(None, "claude-sonnet-5").pdf);
        assert!(get_capabilities_for_model(None, "claude-opus-4.8").pdf);
        // An id that is not in the table still hits the family pattern.
        assert!(get_capabilities_for_model(None, "claude-sonnet-5-5").pdf);
        assert!(!get_capabilities_for_model(None, "gpt-5.6-terra").pdf);
    }

    #[test]
    fn thinking_levels_follow_format_then_pattern_overrides() {
        // Format default: claude-budget exposes the xhigh/max set.
        let levels = get_thinking_levels(None, "claude-haiku-4-5").unwrap();
        assert_eq!(levels, ["none", "low", "medium", "high", "xhigh", "max"]);

        // `claude-opus-4.8` declares `claude-adaptive` and leaves
        // `thinkingCanDisable` at its default, so "none" survives.
        let levels = get_thinking_levels(None, "claude-opus-4.8").unwrap();
        assert!(levels.contains(&"none".to_string()));

        // A model that declares `thinkingCanDisable: false` drops "none".
        let levels = get_thinking_levels(None, "claude-fable-5-1").unwrap();
        assert!(!levels.contains(&"none".to_string()));

        // Pattern override beats the format default (codex cannot disable).
        let levels = get_thinking_levels(Some("codex"), "gpt-5.1-codex").unwrap();
        assert_eq!(levels, ["low", "medium", "high", "xhigh"]);

        // A per-model pattern carries "ultra".
        let levels = get_thinking_levels(Some("codex"), "gpt-5.6-sol").unwrap();
        assert!(levels.contains(&"ultra".to_string()));

        // A non-reasoning model has no levels at all.
        assert!(get_thinking_levels(None, "llama-3.1-8b").is_none());
    }

    #[test]
    fn a_combo_seat_carries_its_level_suffix_and_alias() {
        // Both are picker spellings, not part of the id: `cx` is codex's alias and
        // `(max)` a thinking-level override. Neither is normalised here, so the
        // provider block (keyed `codex`) misses on the alias and the model row
        // misses on the suffix — the seat falls through to the generic patterns.
        let with_suffix =
            aggregate_combo_capabilities(&["codex/gpt-5.6-sol(max)".to_string()], |_| None)
                .unwrap();
        let plain =
            aggregate_combo_capabilities(&["codex/gpt-5.6-sol".to_string()], |_| None).unwrap();
        assert_eq!(with_suffix, plain);
        assert_eq!(plain["contextWindow"], json!(372_000));

        // `cx` is the alias; the same entry comes back under either spelling.
        let by_alias =
            aggregate_combo_capabilities(&["cx/gpt-5.6-sol".to_string()], |_| None).unwrap();
        assert_eq!(by_alias["contextWindow"], json!(372_000));
    }

    #[test]
    fn combo_seat_limits_take_the_minimum_through_nested_combos() {
        let lookup = |name: &str| match name {
            "inner" => Some(vec!["codex/gpt-5.6-sol".to_string()]),
            "loop" => Some(vec!["loop".to_string()]),
            _ => None,
        };
        // 372k from the codex entry, not the 200k floor.
        assert_eq!(
            combo_seat_limits(None, &["cx/gpt-5.6-sol".to_string()], lookup),
            (Some(372_000), Some(128_000))
        );
        // A nested name expands; a self-referential one is cut, not recursed.
        assert_eq!(
            combo_seat_limits(Some("outer"), &["inner".to_string()], lookup),
            (Some(372_000), Some(128_000))
        );
        assert_eq!(
            combo_seat_limits(None, &["loop".to_string()], lookup),
            (None, None)
        );
        // The published output is the smallest seat's, unlike the capability
        // aggregate, which takes the largest.
        let mixed = vec![
            "codex/gpt-5.6-sol".to_string(),
            "oc/jev-1.13-free".to_string(),
        ];
        let (window, output) = combo_seat_limits(None, &mixed, lookup);
        assert_eq!(output, Some(32_000));
        assert_eq!(window, Some(64_000));
    }

    /// A memoised answer must not outlive the source it was computed under.
    ///
    /// Without the generation bump a model resolved with the synced catalog
    /// attached keeps its `vision: true` after the source is detached, so a
    /// capability the dashboard just removed stays in force until restart.
    ///
    /// The source is process-global, so this test installs one. It answers for
    /// its own probe id only: a stub that claimed every model would flip the
    /// answers of the tests running beside it, and the memo would then hand
    /// those wrong answers to everyone.
    #[test]
    fn a_new_catalog_source_discards_the_memoised_answers() {
        let _generation = GENERATION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        const MODEL: &str = "vendor/memo-probe-1";

        // `refine` passes the model through as the caller wrote it, so the
        // probe id arrives with its `vendor/` prefix.
        fn declares_vision(provider: &str, model: &str) -> Option<Value> {
            (provider == "vendor" && model.ends_with("memo-probe-1"))
                .then(|| serde_json::json!({ "vision": true }))
        }
        fn declares_nothing(_provider: &str, _model: &str) -> Option<Value> {
            None
        }

        set_catalog_source(Some(CatalogSource {
            get_modalities: declares_vision,
            get_limits: declares_nothing,
        }));
        assert!(
            get_capabilities_for_model(Some("vendor"), MODEL).vision,
            "the installed source declares vision"
        );
        let generation = SOURCE_GEN.load(std::sync::atomic::Ordering::Relaxed);
        assert!(cached_capabilities(generation, Some("vendor"), MODEL).is_some());

        set_catalog_source(None);
        assert!(
            !get_capabilities_for_model(Some("vendor"), MODEL).vision,
            "detaching the source must drop the memoised vision flag"
        );
    }
}

//! The `/v1` chat entry point.
//!
//! Resolves the client model to a provider/model pair, runs the combo and
//! capacity-adapter paths, then loops over the provider's accounts calling
//! [`handle_chat_core`]. The account loop is the part that must not be
//! skipped: a provider with three connections retries the next one after a
//! rate limit, and the cooldown bookkeeping that makes that safe lives in
//! `services::auth`.
//!
//! `pxpipe` is dropped, so the settings read here does not carry its fields.
//! Request bodies are not persisted.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use router_db::Db;
use router_db::repos::thinking::ThinkingStore;

use crate::catalog::catalog::{
    Capabilities, apply_declared_model_caps, get_capabilities_for_model,
};
use crate::executors::http::ProxyOptions;
use crate::handlers::chat_core::streaming::SaveUsageFn;
use crate::handlers::chat_core::{
    ChatBody, ChatCoreRequest, ChatLog, ChatResult, CredentialsRefreshedFn, handle_chat_core,
};
use crate::runtime_config::http_status;
use crate::services::auth::{
    AccountSelection, SelectedAccount, clear_account_error, get_provider_credentials,
    is_valid_api_key, mark_account_unavailable,
};
use crate::services::capacity_adapter::{
    CapabilityRanker, CapabilityTier, augment_models_with_capacity_adapter, find_combo,
    get_active_adapter_strategy, strip_for_adapter_model,
};
use crate::services::combo::{
    ComboAttempt, ComboOutcome, ComboQueue, ComboSeat, FusionOutcome, FusionTuning,
    detect_required_capabilities, get_rotated_models, handle_fusion_chat, is_zero_content_response,
    run_combo_queue,
};
use crate::services::model::{ModelInfo, get_combo_models, get_model_info};
use crate::services::token_refresh::{check_and_refresh_token, update_provider_credentials};
use crate::translator::concerns::primitives::js_truthy;
use crate::translator::formats::detect_format_by_endpoint;
use crate::utils::bypass_handler::handle_bypass_request;
use crate::utils::chat_log::{TracingChatLog, mask_key};
use crate::utils::error::unavailable_response;
use crate::utils::model_markers::strip_model_context_marker;
use crate::utils::stream::StreamHooks;

/// `trackPendingRequest` / `appendRequestLog` from the chat pipeline.
///
/// `appendRequestLog` is a no-op, so only the pending counter is real.
struct DbHooks;

impl StreamHooks for DbHooks {
    fn track_pending_request(
        &self,
        model: Option<&str>,
        provider: Option<&str>,
        connection_id: Option<&str>,
        pending: bool,
        error: bool,
    ) {
        if let Some(model) = model {
            router_db::stats::track_pending_request(
                model,
                provider,
                connection_id,
                pending,
                error,
                router_db::time::now_ms(),
            );
            // `trackPendingRequest` ends on `scheduleStatsEvent("pending")`.
            crate::services::stats_emitter::emit_pending();
        }
    }

    fn append_request_log(&self, _entry: Value) {}
}

/// The transport-owned part of the request: the body, the client headers and
/// the endpoint the client posted to.
pub struct ChatRequest<'a> {
    pub body: Value,
    /// Lower-cased client headers.
    pub headers: &'a HashMap<String, String>,
    /// The path the client posted to, for endpoint-based format detection.
    pub endpoint: Option<&'a str>,
    pub api_key: Option<String>,
}

fn configured_capabilities(
    config: &router_db::config_cache::ConfigSnapshot,
    provider: &str,
    model: &str,
) -> Capabilities {
    let prefix = config
        .nodes
        .iter()
        .find(|node| node["id"].as_str() == Some(provider))
        .and_then(|node| node["prefix"].as_str());
    let alias =
        prefix.unwrap_or_else(|| crate::providers::registry::registry().alias_for(provider));
    apply_declared_model_caps(
        get_capabilities_for_model(Some(prefix.unwrap_or(provider)), model),
        &config.custom_models,
        provider,
        alias,
        model,
    )
}

fn request_capabilities(
    config: &router_db::config_cache::ConfigSnapshot,
    target: &str,
) -> Capabilities {
    let info = get_model_info(target, Some(&config.aliases), |_| None, &config.nodes);
    configured_capabilities(config, &info.provider, &info.model)
}

/// The chat result a successful combo attempt produced. The combo loop only
/// carries an index, so the body rides out through this slot.
type ResultSlot = Arc<Mutex<Option<ChatResult>>>;

/// `handleChat(request, clientRawRequest)`.
pub async fn handle_chat(db: &Db, request: ChatRequest<'_>) -> ChatResult {
    let mut body = request.body;
    let headers = request.headers;
    let endpoint = request.endpoint;
    let api_key = request.api_key;
    let log: Arc<dyn ChatLog> = Arc::new(TracingChatLog);

    let stripped =
        strip_model_context_marker(body.get("model").and_then(Value::as_str).unwrap_or(""));
    let original = body["model"].as_str().unwrap_or("");
    let keep_explicit_variant = original.split_once('/').is_some_and(|(provider, model)| {
        crate::providers::registry::registry()
            .models_for(provider)
            .iter()
            .any(|entry| entry.id == model)
    });
    let model_str = if keep_explicit_variant {
        original
    } else {
        stripped.model
    }
    .to_string();
    if stripped.context_marker.is_some()
        && !keep_explicit_variant
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("model".into(), json!(model_str));
    }

    if let Some(key) = api_key.as_deref().filter(|k| !k.is_empty()) {
        log.debug("AUTH", &format!("API Key: {}", mask_key(key)));
    } else {
        log.debug("AUTH", "No API key provided (local mode)");
    }

    // A failed settings read must not read as `requireApiKey: false`; that would
    // open the gate whenever the database is unhealthy.
    //
    // The snapshot carries settings, combos, aliases and nodes in one `Arc`, so
    // this request reads them once instead of re-querying and re-parsing each
    // table at every stage below.
    let config = match db.config_snapshot().await {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "chat: settings read failed");
            return ChatResult::error(http_status::SERVICE_UNAVAILABLE, "Settings unavailable");
        }
    };
    let settings = &config.settings;

    if js_truthy(settings.get("requireApiKey").unwrap_or(&Value::Null)) {
        let Some(key) = api_key.as_deref().filter(|k| !k.is_empty()) else {
            return ChatResult::error(http_status::UNAUTHORIZED, "Missing API key");
        };
        if !is_valid_api_key(db, key) {
            return ChatResult::error(http_status::UNAUTHORIZED, "Invalid API key");
        }
    }

    if model_str.is_empty() {
        return ChatResult::error(http_status::BAD_REQUEST, "Missing model");
    }

    let user_agent = headers.get("user-agent").map(String::as_str).unwrap_or("");
    let cc_filter_naming = settings
        .get("ccFilterNaming")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(bypass) = handle_bypass_request(&body, &model_str, user_agent, cc_filter_naming) {
        return ChatResult {
            status: 200,
            headers: vec![
                ("Content-Type".to_string(), bypass.content_type.to_string()),
                ("Access-Control-Allow-Origin".to_string(), "*".to_string()),
            ],
            body: ChatBody::Bytes(bypass.bytes()),
            log: None,
            usage_stats: None,
            error: None,
            resets_at_ms: None,
        };
    }

    let route = Route {
        db: db.clone(),
        headers: Arc::new(headers.clone()),
        endpoint: endpoint.map(str::to_string),
        api_key,
        chain: ComboChain::new(),
        config,
    };
    if let Some(members) = combo_members(&route.config, &model_str) {
        return chat_combo(route, body, model_str, members, false).await.0;
    }

    // The target may still lack a modality the request needs, in which case a
    // capacity-adapter model goes first.
    let required = detect_required_capabilities(&body);
    let (solo, tiers) = plan_models(
        &route.config,
        std::slice::from_ref(&model_str),
        &required,
        &[],
        &[],
    );
    if solo.len() > 1 {
        let strategy = get_active_adapter_strategy(&required, &route.config.settings);
        let mut rotated = get_rotated_models(&solo, Some(&model_str), strategy, 1);
        rotated.sort_by_key(|m| tiers.get(m).copied());
        let branch = Branch {
            chain: ComboChain::new(),
            adapters: Arc::new(solo.iter().filter(|m| **m != model_str).cloned().collect()),
            members: None,
        };
        let queue = ComboQueue::plan(&rotated, &branch, None, |_| false, false);
        return run_queue(route, body, queue).await.0;
    }

    single_model(route, body, model_str, false).await.0
}

/// The request context every hop of a combo expansion shares. Cloned per hop,
/// since a fusion panel runs its members as separate tasks.
#[derive(Clone)]
struct Route {
    db: Db,
    headers: Arc<HashMap<String, String>>,
    endpoint: Option<String>,
    api_key: Option<String>,
    chain: ComboChain,
    config: Arc<router_db::config_cache::ConfigSnapshot>,
}

/// What a queued seat needs from the combo it was planned in.
#[derive(Debug, Clone)]
struct Branch {
    chain: ComboChain,
    /// Models the capacity adapter added; their history is trimmed to fit.
    adapters: Arc<HashSet<String>>,
    /// The seat reruns its combo with only these members.
    members: Option<Vec<String>>,
}

type Seat = ComboSeat<Branch>;
/// A result, plus the seats a nested combo left for its parent to try.
type Hop<'a> = Pin<Box<dyn Future<Output = (ChatResult, Vec<Seat>)> + Send + 'a>>;

/// The members of a combo, or `None` when the name is not one or it is empty.
fn combo_members(
    config: &router_db::config_cache::ConfigSnapshot,
    name: &str,
) -> Option<Vec<String>> {
    get_combo_models(name, |name| find_combo(&config.combos, name).cloned())
}

/// Order `members` for the request: capacity-adapter models first when no member
/// fits, and each model's tier alongside. Tiers are empty when the request needs
/// nothing special.
fn plan_models(
    config: &router_db::config_cache::ConfigSnapshot,
    members: &[String],
    required: &HashSet<String>,
    combos: &[Value],
    chain: &[String],
) -> (Vec<String>, HashMap<String, CapabilityTier>) {
    if required.is_empty() {
        return (members.to_vec(), HashMap::new());
    }
    let capabilities = |target: &str| request_capabilities(config, target);
    let mut ranker = CapabilityRanker::new(required, combos, chain, &capabilities);
    let models = augment_models_with_capacity_adapter(members, &config.settings, &mut ranker);
    let tiers = models.iter().map(|m| (m.clone(), ranker.tier(m))).collect();
    (models, tiers)
}

/// `handleChatCombo(body, modelStr, comboModels, context)`: one level of combo
/// expansion, top-level or nested.
///
/// With `defer_unsupported`, members that would drop an input of this request
/// are returned instead of tried.
fn chat_combo<'a>(
    mut route: Route,
    body: Value,
    name: String,
    members: Vec<String>,
    defer_unsupported: bool,
) -> Hop<'a> {
    Box::pin(async move {
        let outer_chain = route.chain.clone();
        if let Err(error) = push_combo(&mut route.chain, &name) {
            return (ChatResult::error(http_status::BAD_REQUEST, &error), vec![]);
        }
        // A member already being expanded leads back here; the others still work.
        let reachable: Vec<String> = members
            .iter()
            .filter(|m| !m.is_empty() && !route.chain.contains(m))
            .cloned()
            .collect();
        if reachable.is_empty() {
            let error = members
                .iter()
                .find_map(|m| push_combo(&mut route.chain.clone(), m).err())
                .unwrap_or_else(|| "No reachable combo members".to_string());
            return (ChatResult::error(http_status::BAD_REQUEST, &error), vec![]);
        }

        let config = Arc::clone(&route.config);
        let settings = &config.settings;
        let required = detect_required_capabilities(&body);
        let (models, tiers) =
            plan_models(&config, &reachable, &required, &config.combos, &route.chain);
        let strategy = combo_strategy(settings, &name);

        if strategy == "fusion" {
            let (panel, later): (Vec<String>, Vec<String>) = reachable.into_iter().partition(|m| {
                !defer_unsupported || tiers.get(m) != Some(&CapabilityTier::Unsupported)
            });
            let (result, mut deferred) =
                run_fusion(route, body, panel, &name, defer_unsupported).await;
            if !later.is_empty() {
                deferred.push(ComboSeat {
                    model: name,
                    branch: Branch {
                        chain: outer_chain,
                        adapters: Arc::default(),
                        members: Some(later),
                    },
                    may_defer: false,
                    last_resort: true,
                });
            }
            return (result, deferred);
        }

        let sticky = settings
            .get("comboStickyRoundRobinLimit")
            .and_then(Value::as_u64)
            .unwrap_or(1);
        let mut rotated = get_rotated_models(&models, Some(&name), strategy, sticky);
        let tier_of = |m: &String| tiers.get(m).copied().unwrap_or(CapabilityTier::Full);
        // Stable, so fallback and round-robin order survive among equals.
        rotated.sort_by_key(tier_of);
        if rotated.first() != models.first() && !required.is_empty() {
            tracing::info!("COMBO auto-switch for {required:?} -> {}", rotated[0]);
        }
        let ranks: Vec<CapabilityTier> = rotated.iter().map(tier_of).collect();
        let branch = Branch {
            chain: route.chain.clone(),
            adapters: Arc::new(
                models
                    .iter()
                    .filter(|m| !members.contains(m))
                    .cloned()
                    .collect(),
            ),
            members: None,
        };
        let queue = ComboQueue::plan(
            &rotated,
            &branch,
            (!required.is_empty()).then_some(ranks.as_slice()),
            |m| find_combo(&config.combos, m).is_some(),
            defer_unsupported,
        );
        run_queue(route, body, queue).await
    })
}

/// Run a combo's seats and turn the outcome into the client's response. The
/// combo loop only carries an index, so the winning body rides out in a slot.
async fn run_queue(
    route: Route,
    body: Value,
    queue: ComboQueue<Branch>,
) -> (ChatResult, Vec<Seat>) {
    let slot: ResultSlot = Arc::new(Mutex::new(None));
    let (outcome, deferred) = run_combo_queue(queue, |_index, seat: &Seat| {
        let seat = seat.clone();
        let slot = Arc::clone(&slot);
        let mut route = route.clone();
        let body = strip_for_adapter_model(&body, &seat.model, &seat.branch.adapters)
            .unwrap_or_else(|| body.clone());
        async move {
            route.chain = seat.branch.chain;
            let (result, deferred) = match seat.branch.members {
                Some(members) => chat_combo(route, body, seat.model, members, false).await,
                None => single_model(route, body, seat.model, seat.may_defer).await,
            };
            if !result.success() {
                let message = result
                    .error
                    .clone()
                    .unwrap_or_else(|| result.status.to_string());
                return (ComboAttempt::failed(result.status, message), deferred);
            }
            // Only a buffered JSON body can be inspected. A live stream has
            // already begun writing to the client, so it always wins.
            let zero_content = match &result.body {
                ChatBody::Json(text) => {
                    serde_json::from_str::<Value>(text).is_ok_and(|v| is_zero_content_response(&v))
                }
                ChatBody::Bytes(bytes) => serde_json::from_slice::<Value>(bytes)
                    .is_ok_and(|v| is_zero_content_response(&v)),
                ChatBody::Stream(_) => false,
            };
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            let attempt = if zero_content {
                ComboAttempt::zero_content()
            } else {
                ComboAttempt::ok()
            };
            (attempt, deferred)
        }
    })
    .await;
    (combo_result(outcome, &slot), deferred)
}

/// Map a combo outcome onto the response.
fn combo_result(outcome: ComboOutcome, slot: &ResultSlot) -> ChatResult {
    match outcome {
        ComboOutcome::Success { .. } => slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| ChatResult::error(500, "combo produced no response")),
        ComboOutcome::AllFailed {
            status,
            message,
            retry_after,
            retry_after_human,
        } => match retry_after {
            Some(retry_after) => {
                let (code, body, retry_sec) =
                    unavailable_response(status, &message, &retry_after, &retry_after_human);
                let mut result = ChatResult::json(code, &body);
                result.error = Some(message);
                result.headers.push(("retry-after".to_string(), retry_sec));
                result
            }
            None => ChatResult::error(status, &message),
        },
    }
}

/// Combo names already being expanded for this request, outermost first.
///
/// A combo's `models` list is user data and may name another combo, which the
/// single-model path re-enters because the name is not a `provider/model` pair.
/// Nothing stops a combo listing itself, or two combos listing each other, so
/// the expansion is a walk over a graph the caller wrote and needs a guard.
/// Without one the recursion is bounded only by the stack: the process aborts
/// with `has overflowed its stack` instead of answering, and a larger stack only
/// moves the abort further out.
///
/// Carried explicitly rather than in a thread-local: a tokio worker can migrate
/// a task between threads at an await point, so a thread-local push/pop pair
/// would not reliably meet on the same thread.
type ComboChain = Vec<String>;

/// Depth cap for a chain that is long but acyclic.
///
/// A cycle is caught by name, so this only bounds a deep nest of distinct
/// combos. The value is far below any depth that would exhaust a runtime
/// thread's stack, and well above real use.
const MAX_COMBO_DEPTH: usize = 16;

/// Push `name` onto the chain, or return the message explaining why not.
///
/// The message rather than a `ChatResult` because the caller is usually inside a
/// larger expression and only needs the 400; keeping the error small also keeps
/// the future small.
fn push_combo(chain: &mut ComboChain, name: &str) -> Result<(), String> {
    if let Some(at) = chain.iter().position(|n| n == name) {
        let path = chain[at..]
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(name))
            .collect::<Vec<_>>()
            .join(" -> ");
        return Err(format!("Combo cycle: {path}"));
    }
    if chain.len() >= MAX_COMBO_DEPTH {
        return Err(format!("Combo nesting exceeds {MAX_COMBO_DEPTH} levels"));
    }
    chain.push(name.to_string());
    Ok(())
}

/// `handleSingleModelChat(body, modelStr, context)`.
///
/// Boxed because it and [`chat_combo`] call each other: an unboxed cycle makes
/// the compiler's type computation diverge (`E0391`), so the box erases one
/// edge of the cycle.
fn single_model<'a>(
    route: Route,
    body: Value,
    model_str: String,
    defer_unsupported: bool,
) -> Hop<'a> {
    Box::pin(async move {
        let info: ModelInfo = get_model_info(
            &model_str,
            Some(&route.config.aliases),
            |name| find_combo(&route.config.combos, name).cloned(),
            &route.config.nodes,
        );
        if !info.provider.is_empty() {
            return (call_provider(&route, body, info).await, vec![]);
        }
        match combo_members(&route.config, &model_str) {
            Some(members) => chat_combo(route, body, model_str, members, defer_unsupported).await,
            None => {
                let error = ChatResult::error(http_status::BAD_REQUEST, "Invalid model format");
                (error, vec![])
            }
        }
    })
}

/// Send the request to one provider, moving through its accounts until one
/// answers or the failure is not the account's.
async fn call_provider(route: &Route, body: Value, info: ModelInfo) -> ChatResult {
    let log: Arc<dyn ChatLog> = Arc::new(TracingChatLog);
    let Route {
        db,
        headers,
        endpoint,
        api_key,
        config,
        ..
    } = route;
    let endpoint = endpoint.as_deref();

    let provider = info.provider.clone();
    let model = info.model.clone();
    let capabilities = configured_capabilities(config, &provider, &model);
    let user_agent = headers.get("user-agent").map(String::as_str).unwrap_or("");

    let thinking_store = Arc::new(ThinkingStore::new(db.clone()));
    let mut exclude: HashSet<String> = HashSet::new();
    let mut last_error: Option<String> = None;
    let mut last_status: Option<u16> = None;
    let mut last_headers: Vec<(String, String)> = Vec::new();

    loop {
        let selection =
            get_provider_credentials(db, &provider, Some(&exclude), Some(&model), None).await;

        let selected: SelectedAccount = match selection {
            AccountSelection::Selected(account) => *account,
            AccountSelection::AllRateLimited(limited) => {
                let message = last_error
                    .clone()
                    .or_else(|| limited.last_error.clone())
                    .unwrap_or_else(|| "Unavailable".to_string());
                let (code, body, retry_sec) = unavailable_response(
                    http_status::SERVICE_UNAVAILABLE,
                    &format!("[{provider}/{model}] {message}"),
                    &limited.retry_after,
                    &limited.retry_after_human,
                );
                let mut result = ChatResult::json(code, &body);
                result.error = Some(message);
                result.headers.extend(last_headers);
                result.headers.push(("retry-after".to_string(), retry_sec));
                return result;
            }
            AccountSelection::None => {
                if exclude.is_empty() {
                    return ChatResult::error(
                        http_status::NOT_FOUND,
                        &format!("No active credentials for provider: {provider}"),
                    );
                }
                let mut result = ChatResult::error(
                    last_status.unwrap_or(http_status::SERVICE_UNAVAILABLE),
                    &last_error.unwrap_or_else(|| "All accounts unavailable".to_string()),
                );
                result.headers.extend(last_headers);
                return result;
            }
        };

        let connection_id = selected
            .credentials
            .connection_id
            .clone()
            .unwrap_or_default();
        let proxy_options = ProxyOptions::from_value(Some(&Value::Object(
            selected.credentials.provider_specific_data.clone(),
        )));

        let refreshed =
            check_and_refresh_token(&provider, &selected.credentials, &proxy_options, false).await;
        if let Some(patch) = &refreshed.patch {
            update_provider_credentials(db, &connection_id, patch);
        }

        let settings = &config.settings;
        let provider_thinking = settings
            .get("providerThinking")
            .and_then(|p| p.get(&provider))
            .cloned();

        let source_format_override =
            endpoint.and_then(|e| detect_format_by_endpoint(e, Some(&body)));

        let mut core_body = body.clone();
        if let Some(obj) = core_body.as_object_mut() {
            obj.insert("model".into(), json!(format!("{provider}/{model}")));
        }

        let psd = selected.credentials.provider_specific_data.clone();
        let refreshed_connection_id = connection_id.clone();
        // The callbacks outlive this loop iteration, so they own their `Db`.
        let db_for_refresh = db.clone();
        let on_credentials_refreshed: CredentialsRefreshedFn = Arc::new(move |mut patch: Value| {
            if let Some(obj) = patch.as_object_mut() {
                obj.insert(
                    "existingProviderSpecificData".into(),
                    Value::Object(psd.clone()),
                );
                obj.insert("testStatus".into(), json!("active"));
            }
            update_provider_credentials(&db_for_refresh, &refreshed_connection_id, &patch);
        });

        let mut credentials = refreshed.credentials;
        credentials.connection_name = Some(selected.connection_name.clone());

        let save_usage = build_save_usage(db);

        let result = handle_chat_core(ChatCoreRequest {
            body: core_body,
            provider: &provider,
            model: &model,
            capabilities: &capabilities,
            credentials: &mut credentials,
            log: Some(Arc::clone(&log)),
            hooks: Some(Arc::new(DbHooks)),
            client_headers: headers.as_ref(),
            client_body: Some(&body),
            client_endpoint: endpoint,
            connection_id: Some(&connection_id),
            user_agent: Some(user_agent),
            api_key: api_key.as_deref(),
            cc_filter_naming: settings
                .get("ccFilterNaming")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            rtk_enabled: settings
                .get("rtkEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            caveman_enabled: settings
                .get("cavemanEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            caveman_level: Some(
                settings
                    .get("cavemanLevel")
                    .and_then(Value::as_str)
                    .unwrap_or("full"),
            ),
            ponytail_enabled: settings
                .get("ponytailEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            ponytail_level: Some(
                settings
                    .get("ponytailLevel")
                    .and_then(Value::as_str)
                    .unwrap_or("full"),
            ),
            custom_prompt_enabled: settings
                .get("customPromptEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            custom_prompt: settings.get("customPrompt").and_then(Value::as_str),
            thinking_store: Some(Arc::clone(&thinking_store)),
            account_changed: !exclude.is_empty(),
            source_format_override,
            provider_thinking: provider_thinking.as_ref(),
            proxy_options: proxy_options.clone(),
            cancel: None,
            on_credentials_refreshed: Some(on_credentials_refreshed),
            save_usage,
        })
        .await;

        if result.success() {
            clear_account_error(db, &connection_id, &selected.connection, Some(&model)).await;
            return result;
        }

        let resets_at_ms = result.resets_at_ms;

        let relay_edge_error = is_relay_edge_error(&proxy_options, result.status);

        let should_fallback = if relay_edge_error {
            false
        } else {
            mark_account_unavailable(
                db,
                &connection_id,
                result.status,
                result.error.as_deref().unwrap_or(""),
                Some(provider.as_str()),
                Some(model.as_str()),
                resets_at_ms.map(|ms| ms as i64),
            )
            .should_fallback
        };

        if should_fallback {
            exclude.insert(connection_id);
            last_error = result.error;
            last_status = Some(result.status);
            last_headers = result.headers;
            continue;
        }

        return result;
    }
}

/// `handleFusionChat(...)`: run the panel non-streaming, then the judge.
///
/// With `defer_unsupported`, last resorts of nested panel members are returned
/// in member order, whatever order the panel finished in.
async fn run_fusion(
    route: Route,
    body: Value,
    panel: Vec<String>,
    name: &str,
    defer_unsupported: bool,
) -> (ChatResult, Vec<Seat>) {
    let combo_config = route
        .config
        .settings
        .get("comboStrategies")
        .and_then(|c| c.get(name));
    let judge_model = combo_config
        .and_then(|c| c.get("judgeModel"))
        .and_then(Value::as_str);
    let tuning = combo_config
        .and_then(|c| c.get("fusionTuning"))
        .and_then(parse_fusion_tuning);

    let deferred: Arc<Mutex<HashMap<String, Vec<Seat>>>> = Arc::default();
    let members: Arc<HashSet<String>> = Arc::new(panel.iter().cloned().collect());
    let call = {
        let route = route.clone();
        let deferred = Arc::clone(&deferred);
        move |body: Value, model: String| {
            let route = route.clone();
            let deferred = Arc::clone(&deferred);
            let defer = defer_unsupported && members.contains(&model);
            async move {
                let (result, seats) = single_model(route, body, model.clone(), defer).await;
                if !seats.is_empty() {
                    let mut deferred = deferred.lock().unwrap_or_else(|e| e.into_inner());
                    deferred.insert(model, seats);
                }
                result
            }
        }
    };

    let panel_call = call.clone();
    let outcome = handle_fusion_chat(
        &body,
        &panel,
        judge_model,
        tuning,
        move |body: Value, model: String, _is_panel: bool| {
            let call = panel_call(body, model);
            async move {
                let result = call.await;
                if !result.success() {
                    return Err(ComboAttempt::failed(
                        result.status,
                        result.error.clone().unwrap_or_default(),
                    ));
                }
                match result.body {
                    ChatBody::Json(text) => serde_json::from_str::<Value>(&text)
                        .map_err(|_| ComboAttempt::failed(result.status, "unparseable panel body")),
                    _ => Err(ComboAttempt::failed(result.status, "panel body not JSON")),
                }
            }
        },
    )
    .await;

    let result = match outcome {
        FusionOutcome::Judge { body, model } => call(body, model).await,
        FusionOutcome::Direct { model } => call(body, model).await,
        FusionOutcome::Failed { status, message } => ChatResult::error(status, &message),
    };
    let mut deferred = deferred.lock().unwrap_or_else(|e| e.into_inner());
    let deferred = panel
        .iter()
        .filter_map(|m| deferred.remove(m))
        .flatten()
        .collect();
    (result, deferred)
}

fn parse_fusion_tuning(value: &Value) -> Option<FusionTuning> {
    let obj = value.as_object()?;
    let mut tuning = FusionTuning::default();
    if let Some(v) = obj.get("minPanel").and_then(Value::as_u64) {
        tuning.min_panel = v as usize;
    }
    if let Some(v) = obj.get("stragglerGraceMs").and_then(Value::as_u64) {
        tuning.straggler_grace_ms = v;
    }
    if let Some(v) = obj.get("panelHardTimeoutMs").and_then(Value::as_u64) {
        tuning.panel_hard_timeout_ms = v;
    }
    Some(tuning)
}

/// `settings.comboStrategies[name].fallbackStrategy || settings.comboStrategy
/// || "fallback"`.
fn combo_strategy<'a>(settings: &'a Value, name: &str) -> &'a str {
    settings
        .get("comboStrategies")
        .and_then(|c| c.get(name))
        .and_then(|c| c.get("fallbackStrategy"))
        .and_then(Value::as_str)
        .or_else(|| settings.get("comboStrategy").and_then(Value::as_str))
        .unwrap_or("fallback")
}

/// `saveRequestUsage(entry)`. The callback is synchronous, so the write blocks
/// the caller; it is one short `BEGIN IMMEDIATE` on an idle connection.
/// ponytail: sync write inside the stream-complete callback; move to
/// `spawn_blocking` if a slow disk ever shows up in a profile.
fn build_save_usage(db: &Db) -> SaveUsageFn {
    let db = db.clone();
    Arc::new(move |row: Value| {
        let cost = |provider: Option<&str>, model: Option<&str>, tokens: &Value| -> f64 {
            crate::catalog::get_pricing_for_model(provider, model.unwrap_or(""))
                .map(|pricing| crate::catalog::calculate_cost_from_tokens(tokens, pricing))
                .unwrap_or(0.0)
        };
        // `Db::write` retries, so its closure is `Fn`: clone the row per attempt
        // rather than mutating captured state.
        match db.write(|tx| {
            let mut row = row.clone();
            router_db::repos::usage::save_request_usage(tx, &mut row, &cost)
        }) {
            // `saveRequestUsage` fires `update` only when a new row landed.
            Ok(true) => crate::services::stats_emitter::emit_update(),
            Ok(false) => {}
            Err(error) => tracing::warn!("usage write failed: {error}"),
        }
    })
}

/// Whether a status came from the relay hop rather than the provider.
///
/// Cloudflare generates 520-527 at its edge for the Worker, so the credential
/// is not at fault and must not be cooled for it.
fn is_relay_edge_error(proxy_options: &ProxyOptions, status: u16) -> bool {
    proxy_options
        .vercel_relay_url
        .as_deref()
        .map(str::trim)
        .is_some_and(|u| !u.is_empty())
        && (520..=527).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_relay_requests_treat_edge_statuses_as_transport() {
        let relay = ProxyOptions {
            vercel_relay_url: Some("https://x.workers.dev".into()),
            ..ProxyOptions::default()
        };
        assert!(is_relay_edge_error(&relay, 520));
        assert!(is_relay_edge_error(&relay, 527));
        // A provider 4xx/5xx still falls back and cools as before.
        assert!(!is_relay_edge_error(&relay, 429));
        assert!(!is_relay_edge_error(&relay, 500));
        // No relay configured: the status came from the provider directly.
        assert!(!is_relay_edge_error(&ProxyOptions::default(), 520));
    }
}

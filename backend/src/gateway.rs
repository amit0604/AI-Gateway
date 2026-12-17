//! The AI gateway in front of OLLA, vLLM or Ollama.
//!
//! Clients speak either protocol:
//!   * OpenAI  at `/v1/...`             (OpenCode, Open WebUI "OpenAI API" connection, scripts)
//!   * Ollama  at `/ollama/api/...`     (Open WebUI "Ollama API" connection, ollama clients)
//! Upstream connections are either OpenAI-type (base URL ends at /v1) or
//! Ollama-type (server root; its OpenAI-compatible /v1 API is used).
//!
//! Every request carries a personal or service API key. The gateway resolves
//! the user, checks model access, rate limit, quota and concurrency, maps the
//! public model name ("fast") to the upstream one, forwards the request,
//! streams the answer back, and logs metadata and token counts (never content).

use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::StreamExt;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::limits::{self, InflightGuard};
use crate::settings::{self, GeneralSettings};
use crate::state::AppState;
use crate::util::sha256_hex;

// ---------------------------------------------------------------------------
// Callers and models
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct KeyRow {
    key_id: Uuid,
    kind: String,
    user_id: Uuid,
    role: String,
}

struct Caller {
    key_id: Uuid,
    user_id: Uuid,
    is_admin: bool,
    client: String,
    chat_id: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ModelRow {
    name: String,
    upstream_model: String,
    max_concurrency: Option<i32>,
    kind: String,
    base_url: String,
    api_key: Option<String>,
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        let v = v.trim();
        if let Some(t) = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")) {
            return Some(t.trim().to_string());
        }
    }
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn detect_client(headers: &HeaderMap, kind: &str) -> String {
    if kind == "service" || headers.contains_key("x-openwebui-user-email") {
        return "open-webui".into();
    }
    let ua = header_str(headers, "user-agent").unwrap_or_default().to_lowercase();
    if ua.contains("opencode") {
        "opencode".into()
    } else if ua.contains("python") || ua.contains("curl") || ua.contains("node") || ua.contains("ollama") {
        "script".into()
    } else {
        "api".into()
    }
}

/// Finds (or creates) the portal user behind an Open WebUI request.
async fn webui_user(st: &AppState, email: &str, name: Option<&str>) -> ApiResult<Uuid> {
    let email = email.to_lowercase();
    let local = email.split('@').next().unwrap_or(&email).to_string();
    let found: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT id, active FROM users
         WHERE lower(email) = $1 OR username = $2 OR username = $1
         ORDER BY (lower(email) = $1) DESC LIMIT 1",
    )
    .bind(&email)
    .bind(&local)
    .fetch_optional(&st.db)
    .await?;
    if let Some((id, active)) = found {
        if !active {
            return Err(ApiError::Forbidden("your AI access is disabled".into()));
        }
        return Ok(id);
    }
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO users (username, display_name, email, source) VALUES ($1, $2, $3, 'webui')
         ON CONFLICT (username) DO UPDATE SET email = COALESCE(users.email, EXCLUDED.email)
         RETURNING id",
    )
    .bind(&local)
    .bind(name.unwrap_or(""))
    .bind(&email)
    .fetch_one(&st.db)
    .await?;
    Ok(id)
}

async fn authenticate(st: &AppState, headers: &HeaderMap) -> ApiResult<Caller> {
    let key = bearer(headers).ok_or_else(|| {
        ApiError::Unauthorized("missing API key: create one in the AI portal under My keys".into())
    })?;
    let row: Option<KeyRow> = sqlx::query_as(
        "SELECT k.id AS key_id, k.kind, u.id AS user_id, u.role
         FROM api_keys k JOIN users u ON u.id = k.user_id
         WHERE k.key_hash = $1 AND k.revoked_at IS NULL
           AND (k.expires_at IS NULL OR k.expires_at > now()) AND u.active",
    )
    .bind(sha256_hex(&key))
    .fetch_optional(&st.db)
    .await?;
    let row = row.ok_or_else(|| ApiError::Unauthorized("invalid, expired or revoked API key".into()))?;

    let mut caller = Caller {
        key_id: row.key_id,
        user_id: row.user_id,
        is_admin: row.role == "admin",
        client: detect_client(headers, &row.kind),
        chat_id: header_str(headers, "x-openwebui-chat-id"),
    };

    if row.kind == "service" {
        let general: GeneralSettings = settings::load(&st.db, "general").await;
        if general.webui_attribution {
            if let Some(email) = header_str(headers, "x-openwebui-user-email") {
                let name = header_str(headers, "x-openwebui-user-name");
                caller.user_id = webui_user(st, &email, name.as_deref()).await?;
                let (role,): (String,) = sqlx::query_as("SELECT role FROM users WHERE id = $1")
                    .bind(caller.user_id)
                    .fetch_one(&st.db)
                    .await?;
                caller.is_admin = role == "admin";
            }
        }
    }
    Ok(caller)
}

const ACCESS_SQL: &str = "m.enabled AND u.enabled AND (
        $2 OR m.visibility = 'all' OR EXISTS (
            SELECT 1 FROM model_groups mg JOIN user_groups ug ON ug.group_id = mg.group_id
            WHERE mg.model_id = m.id AND ug.user_id = $1))";

async fn accessible_models(st: &AppState, caller: &Caller) -> ApiResult<Vec<(String, String, chrono::DateTime<chrono::Utc>)>> {
    Ok(sqlx::query_as(&format!(
        "SELECT m.name, m.description, m.created_at FROM models m
         JOIN upstreams u ON u.id = m.upstream_id
         WHERE {ACCESS_SQL} ORDER BY m.sort_order, m.name"
    ))
    .bind(caller.user_id)
    .bind(caller.is_admin)
    .fetch_all(&st.db)
    .await?)
}

/// The OpenAI-compatible base URL of an upstream connection.
pub fn openai_base(kind: &str, base_url: &str) -> String {
    let b = base_url.trim_end_matches('/');
    if kind == "ollama" {
        format!("{b}/v1")
    } else {
        b.to_string()
    }
}

// ---------------------------------------------------------------------------
// Request log
// ---------------------------------------------------------------------------

struct LogEntry {
    user_id: Uuid,
    key_id: Uuid,
    model: String,
    upstream_model: String,
    client: String,
    endpoint: &'static str,
    status: i32,
    prompt_tokens: i64,
    completion_tokens: i64,
    latency_ms: i64,
    ttft_ms: Option<i64>,
    stream: bool,
    error: Option<String>,
    chat_id: Option<String>,
}

fn clamp32(v: i64) -> i32 {
    v.clamp(0, i32::MAX as i64) as i32
}

async fn write_log(st: &AppState, e: LogEntry) {
    let res = sqlx::query(
        "INSERT INTO request_log (user_id, key_id, model, upstream_model, client, endpoint, status,
            prompt_tokens, completion_tokens, latency_ms, ttft_ms, stream, error, chat_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(e.user_id)
    .bind(e.key_id)
    .bind(&e.model)
    .bind(&e.upstream_model)
    .bind(&e.client)
    .bind(e.endpoint)
    .bind(e.status)
    .bind(clamp32(e.prompt_tokens))
    .bind(clamp32(e.completion_tokens))
    .bind(clamp32(e.latency_ms))
    .bind(e.ttft_ms.map(clamp32))
    .bind(e.stream)
    .bind(&e.error)
    .bind(&e.chat_id)
    .execute(&st.db)
    .await;
    if let Err(err) = res {
        tracing::warn!("request log write failed: {err}");
    }
    sqlx::query("UPDATE api_keys SET last_used_at = now() WHERE id = $1")
        .bind(e.key_id)
        .execute(&st.db)
        .await
        .ok();
    sqlx::query("UPDATE users SET last_active_at = now() WHERE id = $1")
        .bind(e.user_id)
        .execute(&st.db)
        .await
        .ok();
}

fn usage_of(v: &Value) -> Option<(i64, i64)> {
    let u = v.get("usage")?;
    if u.is_null() {
        return None;
    }
    let p = u.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
    let c = u.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0);
    Some((p, c))
}

fn has_content(v: &Value) -> bool {
    v.get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .map(|c| {
            let d = c.get("delta").or_else(|| c.get("message"));
            let text = |k: &str| {
                d.and_then(|d| d.get(k))
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            };
            text("content")
                || text("reasoning_content")
                || text("reasoning")
                || d.and_then(|d| d.get("tool_calls")).is_some_and(|t| !t.is_null())
                || c.get("text").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
        })
        .unwrap_or(false)
}

/// Splits an SSE byte stream into the JSON objects of its `data:` lines.
#[derive(Default)]
struct SseParser {
    buf: String,
}

impl SseParser {
    fn push(&mut self, chunk: &[u8]) -> Vec<Value> {
        self.buf.push_str(&String::from_utf8_lossy(chunk));
        let mut out = vec![];
        while let Some(pos) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=pos).collect();
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" || data.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                out.push(v);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Shared request path: checks, then the call to the upstream
// ---------------------------------------------------------------------------

struct Prepared {
    resp: reqwest::Response,
    guard: InflightGuard,
    entry: LogEntry,
    started: Instant,
    public_model: String,
}

async fn prepare(
    st: &AppState,
    caller: Caller,
    mut payload: Value,
    endpoint: &'static str,
) -> ApiResult<Prepared> {
    let model_name = payload
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::BadRequest("missing 'model'".into()))?
        .to_string();

    let model: Option<ModelRow> = sqlx::query_as(&format!(
        "SELECT m.name, m.upstream_model, m.max_concurrency, u.kind, u.base_url, u.api_key
         FROM models m JOIN upstreams u ON u.id = m.upstream_id
         WHERE m.name = $3 AND {ACCESS_SQL}"
    ))
    .bind(caller.user_id)
    .bind(caller.is_admin)
    .bind(&model_name)
    .fetch_optional(&st.db)
    .await?;
    let model = model.ok_or_else(|| {
        ApiError::NotFound(format!("model '{model_name}' does not exist or you have no access to it"))
    })?;

    let (policy, _) = limits::effective_policy(&st.db, caller.user_id).await?;
    if !st.limits.check_rpm(caller.user_id, policy.requests_per_minute) {
        return Err(ApiError::TooMany("too many requests per minute, slow down".into()));
    }
    if policy.tokens_per_day.is_some() || policy.tokens_per_month.is_some() {
        let (day, month) = limits::usage(&st.db, &st.cfg.timezone, caller.user_id).await?;
        if policy.tokens_per_day.is_some_and(|l| day >= l) {
            return Err(ApiError::TooMany("daily token quota used up; it resets at midnight".into()));
        }
        if policy.tokens_per_month.is_some_and(|l| month >= l) {
            return Err(ApiError::TooMany("monthly token quota used up".into()));
        }
    }

    payload["model"] = Value::String(model.upstream_model.clone());
    let stream = payload.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if stream && endpoint != "/embeddings" {
        // Ask the upstream for a final usage chunk so tokens can be counted.
        let opts = payload
            .as_object_mut()
            .ok_or_else(|| ApiError::BadRequest("request body must be a JSON object".into()))?
            .entry("stream_options")
            .or_insert_with(|| json!({}));
        if let Some(o) = opts.as_object_mut() {
            o.insert("include_usage".into(), Value::Bool(true));
        }
    }

    let general: GeneralSettings = settings::load(&st.db, "general").await;
    let guard = st
        .limits
        .enter(&model.name, model.max_concurrency, Duration::from_secs(general.queue_timeout_secs))
        .await?;

    let url = format!("{}{}", openai_base(&model.kind, &model.base_url), endpoint);
    let mut req = st.http.post(&url).json(&payload);
    let key = model.api_key.as_deref().map(crate::crypto::open).unwrap_or_default();
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }

    let started = Instant::now();
    let mut entry = LogEntry {
        user_id: caller.user_id,
        key_id: caller.key_id,
        model: model.name.clone(),
        upstream_model: model.upstream_model.clone(),
        client: caller.client,
        endpoint,
        status: 0,
        prompt_tokens: 0,
        completion_tokens: 0,
        latency_ms: 0,
        ttft_ms: None,
        stream,
        error: None,
        chat_id: caller.chat_id,
    };

    match req.send().await {
        Ok(resp) => {
            entry.status = resp.status().as_u16() as i32;
            Ok(Prepared { resp, guard, entry, started, public_model: model.name })
        }
        Err(e) => {
            entry.status = 502;
            entry.latency_ms = started.elapsed().as_millis() as i64;
            entry.error = Some(format!("upstream unreachable: {e}"));
            drop(guard);
            write_log(st, entry).await;
            Err(ApiError::Upstream("the model server is unreachable".into()))
        }
    }
}

/// Reads a failed upstream answer, logs it, and returns its status and text.
async fn upstream_failure(st: &AppState, p: Prepared) -> (StatusCode, String) {
    let Prepared { resp, guard, mut entry, started, .. } = p;
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let text = resp.text().await.unwrap_or_default();
    entry.latency_ms = started.elapsed().as_millis() as i64;
    entry.error = Some(text.chars().take(500).collect());
    drop(guard);
    write_log(st, entry).await;
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or(text);
    (status, msg)
}

// ---------------------------------------------------------------------------
// OpenAI protocol: /v1
// ---------------------------------------------------------------------------

pub async fn list_models(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let caller = authenticate(&st, &headers).await?;
    let data: Vec<Value> = accessible_models(&st, &caller)
        .await?
        .into_iter()
        .map(|(name, desc, created)| {
            json!({ "id": name, "object": "model", "created": created.timestamp(),
                    "owned_by": "ai-portal", "description": desc })
        })
        .collect();
    Ok(Json(json!({ "object": "list", "data": data })))
}

pub async fn chat_completions(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    openai_forward(st, h, body, "/chat/completions").await.unwrap_or_else(|e| e.into_response())
}

pub async fn completions(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    openai_forward(st, h, body, "/completions").await.unwrap_or_else(|e| e.into_response())
}

pub async fn embeddings(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    openai_forward(st, h, body, "/embeddings").await.unwrap_or_else(|e| e.into_response())
}

async fn openai_forward(st: AppState, headers: HeaderMap, body: Bytes, endpoint: &'static str) -> ApiResult<Response> {
    let caller = authenticate(&st, &headers).await?;
    let payload: Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError::BadRequest("request body must be JSON".into()))?;
    let p = prepare(&st, caller, payload, endpoint).await?;

    if !p.resp.status().is_success() {
        let (status, msg) = upstream_failure(&st, p).await;
        let body = json!({ "error": { "message": msg, "type": "upstream_error" } });
        return Ok((status, Json(body)).into_response());
    }

    let Prepared { resp, guard, mut entry, started, public_model } = p;
    if !entry.stream {
        let bytes = resp.bytes().await.unwrap_or_default();
        entry.latency_ms = started.elapsed().as_millis() as i64;
        drop(guard);
        let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) else {
            write_log(&st, entry).await;
            let mut r = Response::new(Body::from(bytes));
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            return Ok(r);
        };
        if let Some((pt, ct)) = usage_of(&v) {
            entry.prompt_tokens = pt;
            entry.completion_tokens = ct;
        }
        // Clients see the public model name, not the upstream one.
        if v.get("model").is_some() {
            v["model"] = Value::String(public_model);
        }
        write_log(&st, entry).await;
        return Ok(Json(v).into_response());
    }

    // Streaming: pass upstream chunks through untouched, parsing SSE lines on
    // the way to find the first token and the usage chunk.
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    let st2 = st.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let mut upstream = resp.bytes_stream();
        let mut parser = SseParser::default();
        let mut content_chunks: i64 = 0;
        let mut usage: Option<(i64, i64)> = None;
        let mut client_gone = false;
        while let Some(chunk) = upstream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    entry.error = Some(format!("stream interrupted: {e}"));
                    break;
                }
            };
            for v in parser.push(&chunk) {
                if has_content(&v) {
                    content_chunks += 1;
                    entry.ttft_ms.get_or_insert(started.elapsed().as_millis() as i64);
                }
                if let Some(u) = usage_of(&v) {
                    usage = Some(u);
                }
            }
            if tx.send(Ok(chunk)).await.is_err() {
                client_gone = true;
                break;
            }
        }
        finish_stream(&st2, entry, started, usage, content_chunks, client_gone).await;
    });
    Ok(stream_response(rx, "text/event-stream"))
}

async fn finish_stream(
    st: &AppState,
    mut entry: LogEntry,
    started: Instant,
    usage: Option<(i64, i64)>,
    content_chunks: i64,
    client_gone: bool,
) {
    entry.latency_ms = started.elapsed().as_millis() as i64;
    match usage {
        Some((p, c)) => {
            entry.prompt_tokens = p;
            entry.completion_tokens = c;
        }
        // No usage chunk (client cancelled, or an upstream that ignores
        // stream_options): one content chunk is roughly one token.
        None => entry.completion_tokens = content_chunks,
    }
    if client_gone {
        entry.status = 499;
        entry.error = Some("client closed the connection".into());
    }
    write_log(st, entry).await;
}

fn stream_response(rx: mpsc::Receiver<Result<Bytes, std::io::Error>>, content_type: &'static str) -> Response {
    let mut r = Response::new(Body::from_stream(ReceiverStream::new(rx)));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    r
}

// ---------------------------------------------------------------------------
// Ollama protocol: /ollama/api, translated to the OpenAI API upstream
// ---------------------------------------------------------------------------

fn ollama_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn ollama_err(e: ApiError) -> Response {
    ollama_error(e.status(), e.message())
}

pub async fn ollama_root() -> &'static str {
    "Ollama is running"
}

pub async fn ollama_version() -> Json<Value> {
    Json(json!({ "version": "0.12.0" }))
}

pub async fn ollama_ps() -> Json<Value> {
    Json(json!({ "models": [] }))
}

pub async fn ollama_tags(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match authenticate(&st, &headers).await {
        Ok(c) => c,
        Err(e) => return ollama_err(e),
    };
    match accessible_models(&st, &caller).await {
        Ok(rows) => {
            let models: Vec<Value> = rows
                .into_iter()
                .map(|(name, desc, created)| {
                    json!({
                        "name": name, "model": name, "modified_at": created.to_rfc3339(),
                        "size": 0, "digest": sha256_hex(&name),
                        "details": { "format": "", "family": "", "families": null,
                                     "parameter_size": "", "quantization_level": "", "description": desc }
                    })
                })
                .collect();
            Json(json!({ "models": models })).into_response()
        }
        Err(e) => ollama_err(e),
    }
}

pub async fn ollama_show(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let caller = match authenticate(&st, &headers).await {
        Ok(c) => c,
        Err(e) => return ollama_err(e),
    };
    let req: Value = serde_json::from_slice(&body).unwrap_or_default();
    let name = req
        .get("model")
        .or_else(|| req.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    match accessible_models(&st, &caller).await {
        Ok(rows) => match rows.into_iter().find(|(n, _, _)| n == name) {
            Some((n, desc, created)) => Json(json!({
                "modelfile": "", "parameters": "", "template": "",
                "details": { "format": "", "family": "", "parameter_size": "", "quantization_level": "" },
                "model_info": {}, "capabilities": ["completion", "tools"],
                "modified_at": created.to_rfc3339(), "description": desc, "name": n
            }))
            .into_response(),
            None => ollama_error(StatusCode::NOT_FOUND, format!("model '{name}' not found")),
        },
        Err(e) => ollama_err(e),
    }
}

/// Ollama message -> OpenAI message.
fn convert_message(m: &Value) -> Value {
    let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
    let content = m.get("content").and_then(Value::as_str).unwrap_or("");
    let mut out = Map::new();
    out.insert("role".into(), json!(role));
    let images: Vec<&str> = m
        .get("images")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if images.is_empty() {
        out.insert("content".into(), json!(content));
    } else {
        let mut parts = vec![json!({ "type": "text", "text": content })];
        for img in images {
            let url = if img.starts_with("data:") { img.to_string() } else { format!("data:image/png;base64,{img}") };
            parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
        }
        out.insert("content".into(), Value::Array(parts));
    }
    if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
        let calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let f = c.get("function").cloned().unwrap_or_default();
                let args = match f.get("arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) => v.to_string(),
                    None => "{}".into(),
                };
                json!({ "id": format!("call_{i}"), "type": "function",
                        "function": { "name": f.get("name").cloned().unwrap_or(json!("")), "arguments": args } })
            })
            .collect();
        out.insert("tool_calls".into(), Value::Array(calls));
    }
    if role == "tool" {
        let id = m.get("tool_call_id").cloned().unwrap_or(json!("call_0"));
        out.insert("tool_call_id".into(), id);
    }
    Value::Object(out)
}

/// Copies Ollama `options` and `format` onto an OpenAI request.
fn apply_options(req: &Value, out: &mut Map<String, Value>) {
    if let Some(o) = req.get("options").and_then(Value::as_object) {
        for (from, to) in [
            ("temperature", "temperature"),
            ("top_p", "top_p"),
            ("top_k", "top_k"),
            ("min_p", "min_p"),
            ("seed", "seed"),
            ("stop", "stop"),
            ("num_predict", "max_tokens"),
            ("presence_penalty", "presence_penalty"),
            ("frequency_penalty", "frequency_penalty"),
            ("repeat_penalty", "repetition_penalty"),
        ] {
            if let Some(v) = o.get(from) {
                if !(to == "max_tokens" && v.as_i64().is_some_and(|n| n < 0)) {
                    out.insert(to.into(), v.clone());
                }
            }
        }
    }
    match req.get("format") {
        Some(Value::String(f)) if f == "json" => {
            out.insert("response_format".into(), json!({ "type": "json_object" }));
        }
        Some(schema @ Value::Object(_)) => {
            out.insert(
                "response_format".into(),
                json!({ "type": "json_schema", "json_schema": { "name": "response", "schema": schema } }),
            );
        }
        _ => {}
    }
}

#[derive(Default)]
struct ToolAcc {
    name: String,
    args: String,
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

pub async fn ollama_chat(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    ollama_generate_like(st, h, body, false).await
}

pub async fn ollama_generate(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    ollama_generate_like(st, h, body, true).await
}

async fn ollama_generate_like(st: AppState, headers: HeaderMap, body: Bytes, generate: bool) -> Response {
    let caller = match authenticate(&st, &headers).await {
        Ok(c) => c,
        Err(e) => return ollama_err(e),
    };
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return ollama_error(StatusCode::BAD_REQUEST, "request body must be JSON");
    };
    let Some(model) = req.get("model").and_then(Value::as_str).map(str::to_string) else {
        return ollama_error(StatusCode::BAD_REQUEST, "missing 'model'");
    };
    let client_stream = req.get("stream").and_then(Value::as_bool).unwrap_or(true);

    let messages: Vec<Value> = if generate {
        let mut m = vec![];
        if let Some(s) = req.get("system").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            m.push(json!({ "role": "system", "content": s }));
        }
        let mut user = json!({ "role": "user", "content": req.get("prompt").and_then(Value::as_str).unwrap_or("") });
        if let Some(imgs) = req.get("images") {
            user["images"] = imgs.clone();
        }
        m.push(convert_message(&user));
        m
    } else {
        req.get("messages")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(convert_message).collect())
            .unwrap_or_default()
    };
    if generate && messages.iter().all(|m| m["content"].as_str() == Some("")) {
        // An empty generate request is Ollama's way to load a model: answer done.
        return Json(json!({ "model": model, "created_at": now_rfc3339(), "response": "",
                            "done": true, "done_reason": "load" }))
        .into_response();
    }

    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    out.insert("messages".into(), Value::Array(messages));
    out.insert("stream".into(), json!(true)); // always stream upstream; aggregate if needed
    if let Some(t) = req.get("tools") {
        out.insert("tools".into(), t.clone());
    }
    apply_options(&req, &mut out);
    if req.get("think").and_then(Value::as_bool) == Some(false) {
        out.insert("chat_template_kwargs".into(), json!({ "enable_thinking": false }));
    }

    let p = match prepare(&st, caller, Value::Object(out), "/chat/completions").await {
        Ok(p) => p,
        Err(e) => return ollama_err(e),
    };
    if !p.resp.status().is_success() {
        let (status, msg) = upstream_failure(&st, p).await;
        return ollama_error(status, msg);
    }
    let Prepared { resp, guard, mut entry, started, public_model } = p;
    entry.stream = client_stream;

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    let st2 = st.clone();
    tokio::spawn(async move {
        let _guard = guard;
        let mut upstream = resp.bytes_stream();
        let mut parser = SseParser::default();
        let mut content = String::new();
        let mut thinking = String::new();
        let mut tools: Vec<ToolAcc> = vec![];
        let mut finish = String::from("stop");
        let mut content_chunks: i64 = 0;
        let mut usage: Option<(i64, i64)> = None;
        let mut client_gone = false;

        let line = |delta_text: &str, delta_think: &str, done: bool, extra: Option<Map<String, Value>>| -> Bytes {
            let mut v = if generate {
                json!({ "model": public_model, "created_at": now_rfc3339(), "response": delta_text, "done": done })
            } else {
                json!({ "model": public_model, "created_at": now_rfc3339(),
                        "message": { "role": "assistant", "content": delta_text }, "done": done })
            };
            if !delta_think.is_empty() {
                if generate {
                    v["thinking"] = json!(delta_think);
                } else {
                    v["message"]["thinking"] = json!(delta_think);
                }
            }
            if let (Some(extra), Some(obj)) = (extra, v.as_object_mut()) {
                for (k, val) in extra {
                    if k == "tool_calls" {
                        if let Some(msg) = obj.get_mut("message") {
                            msg["tool_calls"] = val;
                        }
                    } else {
                        obj.insert(k, val);
                    }
                }
            }
            let mut s = v.to_string();
            s.push('\n');
            Bytes::from(s)
        };

        'outer: while let Some(chunk) = upstream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    entry.error = Some(format!("stream interrupted: {e}"));
                    break;
                }
            };
            for v in parser.push(&chunk) {
                if let Some(u) = usage_of(&v) {
                    usage = Some(u);
                }
                let Some(choice) = v.get("choices").and_then(Value::as_array).and_then(|c| c.first()) else {
                    continue;
                };
                if let Some(f) = choice.get("finish_reason").and_then(Value::as_str) {
                    finish = if f == "length" { "length".into() } else { "stop".into() };
                }
                let d = choice.get("delta").cloned().unwrap_or_default();
                let text = d.get("content").and_then(Value::as_str).unwrap_or("");
                let think = d
                    .get("reasoning_content")
                    .or_else(|| d.get("reasoning"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if let Some(calls) = d.get("tool_calls").and_then(Value::as_array) {
                    for c in calls {
                        let i = c.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                        while tools.len() <= i {
                            tools.push(ToolAcc::default());
                        }
                        if let Some(n) = c.pointer("/function/name").and_then(Value::as_str) {
                            tools[i].name.push_str(n);
                        }
                        if let Some(a) = c.pointer("/function/arguments").and_then(Value::as_str) {
                            tools[i].args.push_str(a);
                        }
                    }
                }
                if text.is_empty() && think.is_empty() {
                    continue;
                }
                content_chunks += 1;
                entry.ttft_ms.get_or_insert(started.elapsed().as_millis() as i64);
                if client_stream {
                    if tx.send(Ok(line(text, think, false, None))).await.is_err() {
                        client_gone = true;
                        break 'outer;
                    }
                } else {
                    content.push_str(text);
                    thinking.push_str(think);
                }
            }
        }

        if !client_gone {
            let elapsed_ns = started.elapsed().as_nanos() as i64;
            let (p, c) = usage.unwrap_or((0, content_chunks));
            let mut extra = Map::new();
            extra.insert("done_reason".into(), json!(finish));
            extra.insert("total_duration".into(), json!(elapsed_ns));
            extra.insert("load_duration".into(), json!(0));
            extra.insert("prompt_eval_count".into(), json!(p));
            extra.insert("prompt_eval_duration".into(), json!(entry.ttft_ms.unwrap_or(0) * 1_000_000));
            extra.insert("eval_count".into(), json!(c));
            extra.insert(
                "eval_duration".into(),
                json!((elapsed_ns - entry.ttft_ms.unwrap_or(0) * 1_000_000).max(0)),
            );
            if !tools.is_empty() {
                let calls: Vec<Value> = tools
                    .iter()
                    .map(|t| {
                        let args: Value = serde_json::from_str(&t.args).unwrap_or_else(|_| json!({}));
                        json!({ "function": { "name": t.name, "arguments": args } })
                    })
                    .collect();
                extra.insert("tool_calls".into(), Value::Array(calls));
            }
            if generate {
                extra.insert("context".into(), json!([]));
            }
            let last = if client_stream {
                line("", "", true, Some(extra))
            } else {
                line(&content, &thinking, true, Some(extra))
            };
            if tx.send(Ok(last)).await.is_err() {
                client_gone = true;
            }
        }
        finish_stream(&st2, entry, started, usage, content_chunks, client_gone).await;
    });
    stream_response(rx, if client_stream { "application/x-ndjson" } else { "application/json" })
}

pub async fn ollama_embed(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    ollama_embed_like(st, h, body, false).await
}

pub async fn ollama_embeddings_legacy(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    ollama_embed_like(st, h, body, true).await
}

async fn ollama_embed_like(st: AppState, headers: HeaderMap, body: Bytes, legacy: bool) -> Response {
    let caller = match authenticate(&st, &headers).await {
        Ok(c) => c,
        Err(e) => return ollama_err(e),
    };
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return ollama_error(StatusCode::BAD_REQUEST, "request body must be JSON");
    };
    let input = if legacy { req.get("prompt") } else { req.get("input") }
        .cloned()
        .unwrap_or(json!(""));
    let payload = json!({ "model": req.get("model").cloned().unwrap_or_default(), "input": input });
    let p = match prepare(&st, caller, payload, "/embeddings").await {
        Ok(p) => p,
        Err(e) => return ollama_err(e),
    };
    if !p.resp.status().is_success() {
        let (status, msg) = upstream_failure(&st, p).await;
        return ollama_error(status, msg);
    }
    let Prepared { resp, guard, mut entry, started, public_model } = p;
    let v: Value = resp.json().await.unwrap_or_default();
    entry.latency_ms = started.elapsed().as_millis() as i64;
    if let Some((pt, _)) = usage_of(&v) {
        entry.prompt_tokens = pt;
    }
    drop(guard);
    write_log(&st, entry).await;
    let vecs: Vec<Value> = v
        .get("data")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|d| d.get("embedding").cloned()).collect())
        .unwrap_or_default();
    if legacy {
        Json(json!({ "embedding": vecs.into_iter().next().unwrap_or(json!([])) })).into_response()
    } else {
        Json(json!({ "model": public_model, "embeddings": vecs })).into_response()
    }
}

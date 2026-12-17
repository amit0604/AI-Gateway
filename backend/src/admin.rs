//! Admin API: users, groups, quotas, AI connections, models, keys, audit, settings.

use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::{audit, check_password_strength, AdminUser};
use crate::error::{ApiError, ApiResult};
use crate::limits::{self, Policy};
use crate::me::{create_key_for, KeyView};
use crate::settings::{self, GeneralSettings, LdapSettings, OidcSettings};
use crate::state::AppState;
use crate::util::hash_password;

fn ok() -> Json<Value> {
    Json(json!({ "ok": true }))
}

// ---------------------------------------------------------------------------
// Users
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct UserRow {
    id: Uuid,
    username: String,
    display_name: String,
    email: Option<String>,
    role: String,
    source: String,
    active: bool,
    created_at: DateTime<Utc>,
    last_login_at: Option<DateTime<Utc>>,
    last_active_at: Option<DateTime<Utc>>,
    groups: Vec<String>,
    requests_30d: i64,
    tokens_30d: i64,
    active_keys: i64,
}

#[derive(Deserialize)]
pub struct UsersQ {
    q: Option<String>,
}

pub async fn list_users(State(st): State<AppState>, _a: AdminUser, Query(q): Query<UsersQ>) -> ApiResult<Json<Vec<UserRow>>> {
    let pattern = q.q.filter(|s| !s.trim().is_empty()).map(|s| format!("%{}%", s.trim().to_lowercase()));
    let rows: Vec<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.email, u.role, u.source, u.active, u.created_at,
                u.last_login_at, u.last_active_at,
                COALESCE((SELECT array_agg(g.name ORDER BY g.name) FROM user_groups ug
                          JOIN groups g ON g.id = ug.group_id WHERE ug.user_id = u.id), '{}') AS groups,
                COALESCE(r.requests, 0)::bigint AS requests_30d, COALESCE(r.tokens, 0)::bigint AS tokens_30d,
                (SELECT count(*) FROM api_keys k WHERE k.user_id = u.id AND k.revoked_at IS NULL)::bigint AS active_keys
         FROM users u
         LEFT JOIN (SELECT user_id, count(*) AS requests, sum(prompt_tokens + completion_tokens) AS tokens
                    FROM request_log WHERE ts >= now() - interval '30 days' GROUP BY user_id) r
           ON r.user_id = u.id
         WHERE $1::text IS NULL OR lower(u.username) LIKE $1 OR lower(u.display_name) LIKE $1
               OR lower(COALESCE(u.email, '')) LIKE $1
         ORDER BY u.last_active_at DESC NULLS LAST, u.username",
    )
    .bind(pattern)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    display_name: Option<String>,
    email: Option<String>,
    role: Option<String>,
    password: String,
}

pub async fn create_user(State(st): State<AppState>, AdminUser(a): AdminUser, Json(r): Json<NewUser>) -> ApiResult<Json<Value>> {
    let username = r.username.trim().to_lowercase();
    if username.is_empty() || username.contains(char::is_whitespace) {
        return Err(ApiError::BadRequest("enter a username without spaces".into()));
    }
    let role = r.role.unwrap_or_else(|| "user".into());
    if role != "admin" && role != "user" {
        return Err(ApiError::BadRequest("role must be admin or user".into()));
    }
    check_password_strength(&r.password)?;
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO users (username, display_name, email, role, source, password_hash, must_change_password)
         VALUES ($1, $2, $3, $4, 'local', $5, TRUE) RETURNING id",
    )
    .bind(&username)
    .bind(r.display_name.unwrap_or_default().trim())
    .bind(r.email.filter(|e| !e.trim().is_empty()).map(|e| e.trim().to_lowercase()))
    .bind(&role)
    .bind(hash_password(&r.password)?)
    .fetch_one(&st.db)
    .await?;
    audit(&st, Some(&a), "user.create", &username, json!({ "role": role })).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn get_user(State(st): State<AppState>, _a: AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let user: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.email, u.role, u.source, u.active, u.created_at,
                u.last_login_at, u.last_active_at, '{}'::text[] AS groups,
                0::bigint AS requests_30d, 0::bigint AS tokens_30d, 0::bigint AS active_keys
         FROM users u WHERE u.id = $1",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let user = user.ok_or_else(|| ApiError::NotFound("user not found".into()))?;
    let groups: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT g.id, g.name, g.source FROM groups g JOIN user_groups ug ON ug.group_id = g.id
         WHERE ug.user_id = $1 ORDER BY g.name",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    let keys: Vec<KeyView> = sqlx::query_as(
        "SELECT id, name, prefix, kind, created_at, last_used_at, expires_at, revoked_at
         FROM api_keys WHERE user_id = $1 ORDER BY revoked_at NULLS FIRST, created_at DESC",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    let override_policy: Option<Policy> = sqlx::query_as(
        "SELECT tokens_per_day, tokens_per_month, requests_per_minute FROM quota_policies WHERE user_id = $1",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let quota = limits::effective_quota(&st.db, &st.cfg.timezone, id).await?;
    let usage = crate::analytics::user_usage(&st, id, 30).await?;
    Ok(Json(json!({
        "user": user,
        "groups": groups.into_iter().map(|(id, name, source)| json!({ "id": id, "name": name, "source": source })).collect::<Vec<_>>(),
        "keys": keys,
        "quota_override": override_policy,
        "quota": quota,
        "usage": usage,
    })))
}

#[derive(Deserialize)]
pub struct PatchUser {
    role: Option<String>,
    active: Option<bool>,
    display_name: Option<String>,
    email: Option<String>,
}

pub async fn patch_user(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(p): Json<PatchUser>,
) -> ApiResult<Json<Value>> {
    if id == a.id && (p.role.as_deref() == Some("user") || p.active == Some(false)) {
        return Err(ApiError::BadRequest("you cannot demote or disable yourself".into()));
    }
    if let Some(r) = &p.role {
        if r != "admin" && r != "user" {
            return Err(ApiError::BadRequest("role must be admin or user".into()));
        }
    }
    let res = sqlx::query(
        "UPDATE users SET role = COALESCE($2, role), active = COALESCE($3, active),
            display_name = COALESCE($4, display_name), email = COALESCE($5, email)
         WHERE id = $1",
    )
    .bind(id)
    .bind(&p.role)
    .bind(p.active)
    .bind(p.display_name.as_deref().map(str::trim))
    .bind(p.email.as_deref().map(|e| e.trim().to_lowercase()))
    .execute(&st.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound("user not found".into()));
    }
    if p.active == Some(false) {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&st.db).await?;
    }
    audit(&st, Some(&a), "user.update", &id.to_string(),
        json!({ "role": p.role, "active": p.active })).await;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct ResetPw {
    password: String,
}

pub async fn reset_password(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(r): Json<ResetPw>,
) -> ApiResult<Json<Value>> {
    check_password_strength(&r.password)?;
    let res = sqlx::query(
        "UPDATE users SET password_hash = $2, must_change_password = TRUE WHERE id = $1 AND source = 'local'",
    )
    .bind(id)
    .bind(hash_password(&r.password)?)
    .execute(&st.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::BadRequest("only local accounts have a password here".into()));
    }
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&st.db).await?;
    audit(&st, Some(&a), "user.reset_password", &id.to_string(), json!({})).await;
    Ok(ok())
}

pub async fn delete_user(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    if id == a.id {
        return Err(ApiError::BadRequest("you cannot delete yourself".into()));
    }
    let name: Option<(String,)> = sqlx::query_as("DELETE FROM users WHERE id = $1 RETURNING username")
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    let (name,) = name.ok_or_else(|| ApiError::NotFound("user not found".into()))?;
    audit(&st, Some(&a), "user.delete", &name, json!({})).await;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct SetGroups {
    group_ids: Vec<Uuid>,
}

/// Sets the user's memberships in local groups. Directory groups are synced
/// at sign-in and are not changed here.
pub async fn set_user_groups(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(r): Json<SetGroups>,
) -> ApiResult<Json<Value>> {
    let mut tx = st.db.begin().await?;
    sqlx::query(
        "DELETE FROM user_groups ug USING groups g
         WHERE ug.group_id = g.id AND ug.user_id = $1 AND g.source = 'local'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO user_groups (user_id, group_id)
         SELECT $1, g.id FROM groups g WHERE g.id = ANY($2) AND g.source = 'local'
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&r.group_ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(&st, Some(&a), "user.groups", &id.to_string(), json!({ "group_ids": r.group_ids })).await;
    Ok(ok())
}

// ---------------------------------------------------------------------------
// Quotas
// ---------------------------------------------------------------------------

#[derive(Deserialize, Serialize)]
pub struct PolicyIn {
    tokens_per_day: Option<i64>,
    tokens_per_month: Option<i64>,
    requests_per_minute: Option<i32>,
}

impl PolicyIn {
    fn check(&self) -> ApiResult<()> {
        if self.tokens_per_day.is_some_and(|v| v < 0)
            || self.tokens_per_month.is_some_and(|v| v < 0)
            || self.requests_per_minute.is_some_and(|v| v < 1)
        {
            return Err(ApiError::BadRequest("limits must be positive (empty = no limit)".into()));
        }
        Ok(())
    }
}

pub async fn get_default_quota(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Policy>> {
    let p: Option<Policy> = sqlx::query_as(
        "SELECT tokens_per_day, tokens_per_month, requests_per_minute FROM quota_policies WHERE scope = 'default'",
    )
    .fetch_optional(&st.db)
    .await?;
    Ok(Json(p.unwrap_or_default()))
}

pub async fn put_default_quota(State(st): State<AppState>, AdminUser(a): AdminUser, Json(p): Json<PolicyIn>) -> ApiResult<Json<Value>> {
    p.check()?;
    sqlx::query(
        "INSERT INTO quota_policies (scope, tokens_per_day, tokens_per_month, requests_per_minute)
         VALUES ('default', $1, $2, $3)
         ON CONFLICT (scope) WHERE scope = 'default' DO UPDATE SET tokens_per_day = $1,
           tokens_per_month = $2, requests_per_minute = $3, updated_at = now()",
    )
    .bind(p.tokens_per_day)
    .bind(p.tokens_per_month)
    .bind(p.requests_per_minute)
    .execute(&st.db)
    .await?;
    audit(&st, Some(&a), "quota.default", "default", json!(p)).await;
    Ok(ok())
}

pub async fn put_user_quota(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(p): Json<PolicyIn>,
) -> ApiResult<Json<Value>> {
    p.check()?;
    sqlx::query(
        "INSERT INTO quota_policies (scope, user_id, tokens_per_day, tokens_per_month, requests_per_minute)
         VALUES ('user', $1, $2, $3, $4)
         ON CONFLICT (user_id) WHERE user_id IS NOT NULL DO UPDATE SET tokens_per_day = $2,
           tokens_per_month = $3, requests_per_minute = $4, updated_at = now()",
    )
    .bind(id)
    .bind(p.tokens_per_day)
    .bind(p.tokens_per_month)
    .bind(p.requests_per_minute)
    .execute(&st.db)
    .await?;
    audit(&st, Some(&a), "quota.user", &id.to_string(), json!(p)).await;
    Ok(ok())
}

pub async fn delete_user_quota(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM quota_policies WHERE user_id = $1").bind(id).execute(&st.db).await?;
    audit(&st, Some(&a), "quota.user.remove", &id.to_string(), json!({})).await;
    Ok(ok())
}

pub async fn put_group_quota(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(p): Json<PolicyIn>,
) -> ApiResult<Json<Value>> {
    p.check()?;
    sqlx::query(
        "INSERT INTO quota_policies (scope, group_id, tokens_per_day, tokens_per_month, requests_per_minute)
         VALUES ('group', $1, $2, $3, $4)
         ON CONFLICT (group_id) WHERE group_id IS NOT NULL DO UPDATE SET tokens_per_day = $2,
           tokens_per_month = $3, requests_per_minute = $4, updated_at = now()",
    )
    .bind(id)
    .bind(p.tokens_per_day)
    .bind(p.tokens_per_month)
    .bind(p.requests_per_minute)
    .execute(&st.db)
    .await?;
    audit(&st, Some(&a), "quota.group", &id.to_string(), json!(p)).await;
    Ok(ok())
}

pub async fn delete_group_quota(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM quota_policies WHERE group_id = $1").bind(id).execute(&st.db).await?;
    audit(&st, Some(&a), "quota.group.remove", &id.to_string(), json!({})).await;
    Ok(ok())
}

// ---------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct GroupRow {
    id: Uuid,
    name: String,
    description: String,
    source: String,
    members: i64,
    models: i64,
    tokens_per_day: Option<i64>,
    tokens_per_month: Option<i64>,
    requests_per_minute: Option<i32>,
    has_quota: bool,
}

pub async fn list_groups(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<GroupRow>>> {
    let rows: Vec<GroupRow> = sqlx::query_as(
        "SELECT g.id, g.name, g.description, g.source,
                (SELECT count(*) FROM user_groups ug WHERE ug.group_id = g.id)::bigint AS members,
                (SELECT count(*) FROM model_groups mg WHERE mg.group_id = g.id)::bigint AS models,
                q.tokens_per_day, q.tokens_per_month, q.requests_per_minute, (q.id IS NOT NULL) AS has_quota
         FROM groups g LEFT JOIN quota_policies q ON q.group_id = g.id
         ORDER BY g.name",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct GroupIn {
    name: Option<String>,
    description: Option<String>,
}

pub async fn create_group(State(st): State<AppState>, AdminUser(a): AdminUser, Json(g): Json<GroupIn>) -> ApiResult<Json<Value>> {
    let name = g.name.unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("enter a group name".into()));
    }
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO groups (name, description, source) VALUES ($1, $2, 'local') RETURNING id",
    )
    .bind(&name)
    .bind(g.description.unwrap_or_default().trim())
    .fetch_one(&st.db)
    .await?;
    audit(&st, Some(&a), "group.create", &name, json!({})).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn patch_group(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(g): Json<GroupIn>,
) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE groups SET description = COALESCE($2, description) WHERE id = $1")
        .bind(id)
        .bind(g.description.as_deref().map(str::trim))
        .execute(&st.db)
        .await?;
    audit(&st, Some(&a), "group.update", &id.to_string(), json!({})).await;
    Ok(ok())
}

pub async fn delete_group(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let name: Option<(String,)> = sqlx::query_as("DELETE FROM groups WHERE id = $1 RETURNING name")
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    let (name,) = name.ok_or_else(|| ApiError::NotFound("group not found".into()))?;
    audit(&st, Some(&a), "group.delete", &name, json!({})).await;
    Ok(ok())
}

pub async fn group_members(State(st): State<AppState>, _a: AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name FROM users u JOIN user_groups ug ON ug.user_id = u.id
         WHERE ug.group_id = $1 ORDER BY u.username",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, u, d)| json!({ "id": id, "username": u, "display_name": d }))
        .collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct MembersIn {
    user_ids: Vec<Uuid>,
}

pub async fn set_group_members(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(m): Json<MembersIn>,
) -> ApiResult<Json<Value>> {
    let (source,): (String,) = sqlx::query_as("SELECT source FROM groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("group not found".into()))?;
    if source != "local" {
        return Err(ApiError::BadRequest("members of directory groups come from the directory".into()));
    }
    let mut tx = st.db.begin().await?;
    sqlx::query("DELETE FROM user_groups WHERE group_id = $1").bind(id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO user_groups (user_id, group_id) SELECT u, $1 FROM unnest($2::uuid[]) AS u
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(&m.user_ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(&st, Some(&a), "group.members", &id.to_string(), json!({ "count": m.user_ids.len() })).await;
    Ok(ok())
}

// ---------------------------------------------------------------------------
// AI connections (upstreams)
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct UpstreamRow {
    id: Uuid,
    name: String,
    kind: String,
    base_url: String,
    has_key: bool,
    enabled: bool,
    created_at: DateTime<Utc>,
    models: i64,
}

pub async fn list_upstreams(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<UpstreamRow>>> {
    let rows: Vec<UpstreamRow> = sqlx::query_as(
        "SELECT u.id, u.name, u.kind, u.base_url, (COALESCE(u.api_key, '') <> '') AS has_key, u.enabled,
                u.created_at, (SELECT count(*) FROM models m WHERE m.upstream_id = u.id)::bigint AS models
         FROM upstreams u ORDER BY u.name",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct UpstreamIn {
    name: Option<String>,
    kind: Option<String>,
    base_url: Option<String>,
    /// None = keep, "" = clear.
    api_key: Option<String>,
    enabled: Option<bool>,
}

fn check_kind(k: &str) -> ApiResult<()> {
    if k != "openai" && k != "ollama" {
        return Err(ApiError::BadRequest("connection type must be openai or ollama".into()));
    }
    Ok(())
}

fn check_url(u: &str) -> ApiResult<String> {
    let u = u.trim().trim_end_matches('/').to_string();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err(ApiError::BadRequest("the address must start with http:// or https://".into()));
    }
    Ok(u)
}

pub async fn create_upstream(State(st): State<AppState>, AdminUser(a): AdminUser, Json(u): Json<UpstreamIn>) -> ApiResult<Json<Value>> {
    let name = u.name.unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("enter a name".into()));
    }
    let kind = u.kind.unwrap_or_else(|| "openai".into());
    check_kind(&kind)?;
    let url = check_url(&u.base_url.unwrap_or_default())?;
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO upstreams (name, kind, base_url, api_key, enabled) VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(&name)
    .bind(&kind)
    .bind(&url)
    .bind(u.api_key.filter(|k| !k.is_empty()).map(|k| crate::crypto::seal(&k)))
    .bind(u.enabled.unwrap_or(true))
    .fetch_one(&st.db)
    .await?;
    audit(&st, Some(&a), "connection.create", &name, json!({ "kind": kind, "url": url })).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn patch_upstream(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(u): Json<UpstreamIn>,
) -> ApiResult<Json<Value>> {
    if let Some(k) = &u.kind {
        check_kind(k)?;
    }
    let url = match &u.base_url {
        Some(b) => Some(check_url(b)?),
        None => None,
    };
    let key = u.api_key.as_ref().map(|k| if k.is_empty() { None } else { Some(crate::crypto::seal(k)) });
    sqlx::query(
        "UPDATE upstreams SET name = COALESCE($2, name), kind = COALESCE($3, kind),
            base_url = COALESCE($4, base_url), enabled = COALESCE($5, enabled),
            api_key = CASE WHEN $6 THEN $7 ELSE api_key END
         WHERE id = $1",
    )
    .bind(id)
    .bind(u.name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(&u.kind)
    .bind(url)
    .bind(u.enabled)
    .bind(key.is_some())
    .bind(key.flatten())
    .execute(&st.db)
    .await?;
    audit(&st, Some(&a), "connection.update", &id.to_string(), json!({ "enabled": u.enabled })).await;
    Ok(ok())
}

pub async fn delete_upstream(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM models WHERE upstream_id = $1")
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    if n > 0 {
        return Err(ApiError::Conflict(format!("{n} models use this connection; delete or move them first")));
    }
    sqlx::query("DELETE FROM upstreams WHERE id = $1").bind(id).execute(&st.db).await?;
    audit(&st, Some(&a), "connection.delete", &id.to_string(), json!({})).await;
    Ok(ok())
}

/// Lists the models an AI server offers: `/models` on OpenAI-type servers,
/// `/api/tags` on Ollama-type ones.
async fn discover_models(st: &AppState, kind: &str, base_url: &str, api_key: &str) -> ApiResult<(Vec<Value>, u128)> {
    let base = base_url.trim_end_matches('/');
    let url = if kind == "ollama" { format!("{base}/api/tags") } else { format!("{base}/models") };
    let mut req = st.http.get(&url).timeout(Duration::from_secs(10));
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }
    let t = Instant::now();
    let resp = req
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("cannot reach {url}: {e}")))?;
    let ms = t.elapsed().as_millis();
    if !resp.status().is_success() {
        return Err(ApiError::Upstream(format!("{url} answered {}", resp.status())));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|_| ApiError::Upstream(format!("{url} did not answer JSON; check the connection type and address")))?;
    let list: Vec<Value> = if kind == "ollama" {
        v.get("models")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|m| {
                        json!({
                            "id": m.get("name").or_else(|| m.get("model")).cloned().unwrap_or_default(),
                            "size": m.get("size").cloned().unwrap_or(Value::Null),
                            "details": m.get("details").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        v.get("data")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|m| json!({ "id": m.get("id").cloned().unwrap_or_default(),
                                     "owned_by": m.get("owned_by").cloned().unwrap_or(Value::Null),
                                     "max_model_len": m.get("max_model_len").cloned().unwrap_or(Value::Null) }))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok((list, ms))
}

pub async fn discover_upstream(State(st): State<AppState>, _a: AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let row: Option<(String, String, Option<String>)> =
        sqlx::query_as("SELECT kind, base_url, api_key FROM upstreams WHERE id = $1")
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    let (kind, url, key) = row.ok_or_else(|| ApiError::NotFound("connection not found".into()))?;
    let key = key.as_deref().map(crate::crypto::open).unwrap_or_default();
    let (mut list, ms) = discover_models(&st, &kind, &url, &key).await?;
    let imported: Vec<(String, String)> =
        sqlx::query_as("SELECT upstream_model, name FROM models WHERE upstream_id = $1")
            .bind(id)
            .fetch_all(&st.db)
            .await?;
    for m in list.iter_mut() {
        let mid = m["id"].as_str().unwrap_or_default().to_string();
        let names: Vec<&String> = imported.iter().filter(|(u, _)| *u == mid).map(|(_, n)| n).collect();
        m["published_as"] = json!(names);
    }
    Ok(Json(json!({ "latency_ms": ms, "models": list })))
}

/// Tests an address before it is saved.
pub async fn probe_upstream(State(st): State<AppState>, _a: AdminUser, Json(u): Json<UpstreamIn>) -> ApiResult<Json<Value>> {
    let kind = u.kind.unwrap_or_else(|| "openai".into());
    check_kind(&kind)?;
    let url = check_url(&u.base_url.unwrap_or_default())?;
    let (list, ms) = discover_models(&st, &kind, &url, u.api_key.as_deref().unwrap_or("")).await?;
    Ok(Json(json!({ "latency_ms": ms, "models": list })))
}

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct ModelRow {
    id: Uuid,
    name: String,
    upstream_id: Uuid,
    upstream_name: String,
    upstream_model: String,
    description: String,
    enabled: bool,
    visibility: String,
    max_concurrency: Option<i32>,
    sort_order: i32,
    group_ids: Vec<Uuid>,
    requests_30d: i64,
    tokens_30d: i64,
    users_30d: i64,
}

pub async fn list_models(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<ModelRow>>> {
    let rows: Vec<ModelRow> = sqlx::query_as(
        "SELECT m.id, m.name, m.upstream_id, u.name AS upstream_name, m.upstream_model, m.description,
                m.enabled, m.visibility, m.max_concurrency, m.sort_order,
                COALESCE((SELECT array_agg(mg.group_id) FROM model_groups mg WHERE mg.model_id = m.id), '{}') AS group_ids,
                COALESCE(r.requests, 0)::bigint AS requests_30d, COALESCE(r.tokens, 0)::bigint AS tokens_30d,
                COALESCE(r.users, 0)::bigint AS users_30d
         FROM models m JOIN upstreams u ON u.id = m.upstream_id
         LEFT JOIN (SELECT model, count(*) AS requests, sum(prompt_tokens + completion_tokens) AS tokens,
                           count(DISTINCT user_id) AS users
                    FROM request_log WHERE ts >= now() - interval '30 days' GROUP BY model) r ON r.model = m.name
         ORDER BY m.sort_order, m.name",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct ModelIn {
    name: String,
    upstream_id: Uuid,
    upstream_model: String,
    description: Option<String>,
    enabled: Option<bool>,
    visibility: Option<String>,
    max_concurrency: Option<i32>,
    sort_order: Option<i32>,
    group_ids: Option<Vec<Uuid>>,
}

fn check_model(m: &ModelIn) -> ApiResult<()> {
    let n = m.name.trim();
    if n.is_empty() || n.len() > 100 || n.contains(char::is_whitespace) {
        return Err(ApiError::BadRequest("the model name must be 1-100 characters without spaces".into()));
    }
    if m.upstream_model.trim().is_empty() {
        return Err(ApiError::BadRequest("choose the model on the server".into()));
    }
    if let Some(v) = &m.visibility {
        if v != "all" && v != "groups" {
            return Err(ApiError::BadRequest("visibility must be all or groups".into()));
        }
    }
    if m.max_concurrency.is_some_and(|c| c < 1) {
        return Err(ApiError::BadRequest("concurrency must be at least 1 (empty = no limit)".into()));
    }
    Ok(())
}

async fn set_model_groups(tx: &mut sqlx::PgConnection, id: Uuid, groups: &[Uuid]) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM model_groups WHERE model_id = $1").bind(id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO model_groups (model_id, group_id) SELECT $1, g FROM unnest($2::uuid[]) AS g ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(groups)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub async fn create_model(State(st): State<AppState>, AdminUser(a): AdminUser, Json(m): Json<ModelIn>) -> ApiResult<Json<Value>> {
    check_model(&m)?;
    let mut tx = st.db.begin().await?;
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO models (name, upstream_id, upstream_model, description, enabled, visibility, max_concurrency, sort_order)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(m.name.trim())
    .bind(m.upstream_id)
    .bind(m.upstream_model.trim())
    .bind(m.description.clone().unwrap_or_default())
    .bind(m.enabled.unwrap_or(true))
    .bind(m.visibility.clone().unwrap_or_else(|| "all".into()))
    .bind(m.max_concurrency)
    .bind(m.sort_order.unwrap_or(0))
    .fetch_one(&mut *tx)
    .await?;
    set_model_groups(&mut tx, id, m.group_ids.as_deref().unwrap_or(&[])).await?;
    tx.commit().await?;
    audit(&st, Some(&a), "model.create", m.name.trim(), json!({ "upstream_model": m.upstream_model })).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_model(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(m): Json<ModelIn>,
) -> ApiResult<Json<Value>> {
    check_model(&m)?;
    let mut tx = st.db.begin().await?;
    let res = sqlx::query(
        "UPDATE models SET name = $2, upstream_id = $3, upstream_model = $4, description = $5, enabled = $6,
            visibility = $7, max_concurrency = $8, sort_order = $9 WHERE id = $1",
    )
    .bind(id)
    .bind(m.name.trim())
    .bind(m.upstream_id)
    .bind(m.upstream_model.trim())
    .bind(m.description.clone().unwrap_or_default())
    .bind(m.enabled.unwrap_or(true))
    .bind(m.visibility.clone().unwrap_or_else(|| "all".into()))
    .bind(m.max_concurrency)
    .bind(m.sort_order.unwrap_or(0))
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound("model not found".into()));
    }
    if let Some(g) = &m.group_ids {
        set_model_groups(&mut tx, id, g).await?;
    }
    tx.commit().await?;
    audit(&st, Some(&a), "model.update", m.name.trim(),
        json!({ "enabled": m.enabled, "visibility": m.visibility, "max_concurrency": m.max_concurrency })).await;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct ToggleIn {
    enabled: bool,
}

pub async fn toggle_model(
    State(st): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(t): Json<ToggleIn>,
) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE models SET enabled = $2 WHERE id = $1").bind(id).bind(t.enabled).execute(&st.db).await?;
    audit(&st, Some(&a), "model.toggle", &id.to_string(), json!({ "enabled": t.enabled })).await;
    Ok(ok())
}

pub async fn delete_model(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    let name: Option<(String,)> = sqlx::query_as("DELETE FROM models WHERE id = $1 RETURNING name")
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    let (name,) = name.ok_or_else(|| ApiError::NotFound("model not found".into()))?;
    audit(&st, Some(&a), "model.delete", &name, json!({})).await;
    Ok(ok())
}

#[derive(Deserialize)]
pub struct ImportIn {
    upstream_id: Uuid,
    models: Vec<String>,
}

/// Publishes server models under their own names, skipping names already taken.
pub async fn import_models(State(st): State<AppState>, AdminUser(a): AdminUser, Json(r): Json<ImportIn>) -> ApiResult<Json<Value>> {
    let mut created = vec![];
    for m in r.models.iter().map(|m| m.trim()).filter(|m| !m.is_empty()) {
        let res = sqlx::query(
            "INSERT INTO models (name, upstream_id, upstream_model) VALUES ($1, $2, $1) ON CONFLICT (name) DO NOTHING",
        )
        .bind(m)
        .bind(r.upstream_id)
        .execute(&st.db)
        .await?;
        if res.rows_affected() > 0 {
            created.push(m.to_string());
        }
    }
    audit(&st, Some(&a), "model.import", &r.upstream_id.to_string(), json!({ "models": created })).await;
    Ok(Json(json!({ "created": created })))
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct AdminKeyRow {
    id: Uuid,
    name: String,
    prefix: String,
    kind: String,
    user_id: Uuid,
    username: String,
    display_name: String,
    created_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
    expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
    requests_30d: i64,
}

pub async fn list_keys(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Vec<AdminKeyRow>>> {
    let rows: Vec<AdminKeyRow> = sqlx::query_as(
        "SELECT k.id, k.name, k.prefix, k.kind, k.user_id, u.username, u.display_name, k.created_at,
                k.last_used_at, k.expires_at, k.revoked_at,
                (SELECT count(*) FROM request_log r WHERE r.key_id = k.id AND r.ts >= now() - interval '30 days')::bigint AS requests_30d
         FROM api_keys k JOIN users u ON u.id = k.user_id
         ORDER BY k.revoked_at NULLS FIRST, k.last_used_at DESC NULLS LAST, k.created_at DESC",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct AdminNewKey {
    user_id: Option<Uuid>,
    name: String,
    kind: Option<String>,
    expires_days: Option<i32>,
}

pub async fn create_key(State(st): State<AppState>, AdminUser(a): AdminUser, Json(r): Json<AdminNewKey>) -> ApiResult<Json<Value>> {
    let kind = r.kind.unwrap_or_else(|| "personal".into());
    if kind != "personal" && kind != "service" {
        return Err(ApiError::BadRequest("key type must be personal or service".into()));
    }
    let owner = r.user_id.unwrap_or(a.id);
    create_key_for(&st, &a, owner, &r.name, &kind, r.expires_days).await.map(Json)
}

pub async fn revoke_key(State(st): State<AppState>, AdminUser(a): AdminUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE api_keys SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
        .bind(id)
        .execute(&st.db)
        .await?;
    audit(&st, Some(&a), "key.revoke", &id.to_string(), json!({})).await;
    Ok(ok())
}

// ---------------------------------------------------------------------------
// Audit log
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AuditQ {
    before_id: Option<i64>,
    limit: Option<i64>,
    q: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct AuditRow {
    id: i64,
    ts: DateTime<Utc>,
    actor_name: String,
    action: String,
    target: String,
    details: Value,
}

pub async fn audit_log(State(st): State<AppState>, _a: AdminUser, Query(q): Query<AuditQ>) -> ApiResult<Json<Vec<AuditRow>>> {
    let pattern = q.q.filter(|s| !s.trim().is_empty()).map(|s| format!("%{}%", s.trim().to_lowercase()));
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT id, ts, actor_name, action, target, details FROM audit_log
         WHERE ($1::bigint IS NULL OR id < $1)
           AND ($2::text IS NULL OR lower(actor_name) LIKE $2 OR lower(action) LIKE $2 OR lower(target) LIKE $2)
         ORDER BY id DESC LIMIT $3",
    )
    .bind(q.before_id)
    .bind(pattern)
    .bind(q.limit.unwrap_or(100).clamp(1, 500))
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn ldap_view(mut l: LdapSettings) -> Value {
    let has = !l.app_password.is_empty();
    l.app_password = String::new();
    let mut v = json!(l);
    v["has_app_password"] = json!(has);
    v
}

fn oidc_view(mut o: OidcSettings) -> Value {
    let has = !o.client_secret.is_empty();
    o.client_secret = String::new();
    let mut v = json!(o);
    v["has_client_secret"] = json!(has);
    v
}

pub async fn get_settings(State(st): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    let g: GeneralSettings = settings::load(&st.db, "general").await;
    let l: LdapSettings = settings::load(&st.db, "ldap").await;
    let o: OidcSettings = settings::load(&st.db, "oidc").await;
    let redirect = format!("{}/api/auth/oidc/callback", g.portal_url.trim_end_matches('/'));
    Ok(Json(json!({
        "general": g, "ldap": ldap_view(l), "oidc": oidc_view(o),
        "oidc_redirect_uri": redirect, "timezone": st.cfg.timezone,
    })))
}

pub async fn put_general(State(st): State<AppState>, AdminUser(a): AdminUser, Json(mut g): Json<GeneralSettings>) -> ApiResult<Json<Value>> {
    g.portal_url = g.portal_url.trim().trim_end_matches('/').to_string();
    if !g.portal_url.is_empty() {
        check_url(&g.portal_url)?;
    }
    g.session_days = g.session_days.clamp(1, 90);
    g.retention_days = g.retention_days.max(0);
    g.queue_timeout_secs = g.queue_timeout_secs.clamp(5, 600);
    settings::save(&st.db, "general", &g).await?;
    audit(&st, Some(&a), "settings.general", "general", json!(g)).await;
    Ok(ok())
}

/// Merges a submitted LDAP form with the stored one: an empty password keeps the stored one.
async fn merged_ldap(st: &AppState, mut l: LdapSettings) -> LdapSettings {
    if l.app_password.is_empty() {
        let old: LdapSettings = settings::load(&st.db, "ldap").await;
        l.app_password = old.app_password;
    }
    l
}

async fn merged_oidc(st: &AppState, mut o: OidcSettings) -> OidcSettings {
    if o.client_secret.is_empty() {
        let old: OidcSettings = settings::load(&st.db, "oidc").await;
        o.client_secret = old.client_secret;
    }
    o.issuer_url = o.issuer_url.trim().trim_end_matches('/').to_string();
    o
}

pub async fn put_ldap(State(st): State<AppState>, AdminUser(a): AdminUser, Json(l): Json<LdapSettings>) -> ApiResult<Json<Value>> {
    let l = merged_ldap(&st, l).await;
    if l.enabled && (l.host.trim().is_empty() || l.search_base.trim().is_empty()) {
        return Err(ApiError::BadRequest("enter the LDAP host and search base".into()));
    }
    settings::save(&st.db, "ldap", &l).await?;
    audit(&st, Some(&a), "settings.ldap", "ldap", ldap_view(l)).await;
    Ok(ok())
}

pub async fn test_ldap(State(st): State<AppState>, _a: AdminUser, Json(l): Json<LdapSettings>) -> ApiResult<Json<Value>> {
    let l = merged_ldap(&st, l).await;
    match crate::ldap::test(&l).await {
        Ok(n) => Ok(Json(json!({ "ok": true, "entries": n }))),
        Err(e) => Ok(Json(json!({ "ok": false, "error": format!("{e:#}") }))),
    }
}

pub async fn put_oidc(State(st): State<AppState>, AdminUser(a): AdminUser, Json(o): Json<OidcSettings>) -> ApiResult<Json<Value>> {
    let o = merged_oidc(&st, o).await;
    if o.enabled && (o.issuer_url.is_empty() || o.client_id.trim().is_empty()) {
        return Err(ApiError::BadRequest("enter the issuer URL and client ID".into()));
    }
    settings::save(&st.db, "oidc", &o).await?;
    audit(&st, Some(&a), "settings.oidc", "oidc", oidc_view(o)).await;
    Ok(ok())
}

pub async fn test_oidc(State(st): State<AppState>, _a: AdminUser, Json(o): Json<OidcSettings>) -> ApiResult<Json<Value>> {
    let o = merged_oidc(&st, o).await;
    match crate::oidc::test(&o).await {
        Ok(v) => Ok(Json(json!({ "ok": true, "discovery": v }))),
        Err(e) => Ok(Json(json!({ "ok": false, "error": format!("{e:#}") }))),
    }
}

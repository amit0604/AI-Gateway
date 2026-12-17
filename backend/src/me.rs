//! Self-service endpoints for every signed-in user: profile, quota, usage,
//! models they can use, and their own API keys.

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::{audit, CurrentUser};
use crate::error::{ApiError, ApiResult};
use crate::limits;
use crate::settings::{self, GeneralSettings};
use crate::state::AppState;
use crate::util::new_api_key;

#[derive(Serialize, sqlx::FromRow)]
pub struct KeyView {
    pub id: Uuid,
    pub name: String,
    pub prefix: String,
    pub kind: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

pub async fn me(State(st): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let quota = limits::effective_quota(&st.db, &st.cfg.timezone, user.id).await?;
    let groups: Vec<(String,)> = sqlx::query_as(
        "SELECT g.name FROM groups g JOIN user_groups ug ON ug.group_id = g.id
         WHERE ug.user_id = $1 ORDER BY g.name",
    )
    .bind(user.id)
    .fetch_all(&st.db)
    .await?;
    let general: GeneralSettings = settings::load(&st.db, "general").await;
    Ok(Json(json!({
        "user": user,
        "groups": groups.into_iter().map(|g| g.0).collect::<Vec<_>>(),
        "quota": quota,
        "portal_url": general.portal_url,
    })))
}

#[derive(Deserialize)]
pub struct DaysQ {
    pub days: Option<i32>,
}

pub async fn my_usage(
    State(st): State<AppState>,
    user: CurrentUser,
    Query(q): Query<DaysQ>,
) -> ApiResult<Json<Value>> {
    let days = q.days.unwrap_or(30).clamp(1, 366);
    crate::analytics::user_usage(&st, user.id, days).await.map(Json)
}

pub async fn my_models(State(st): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, Option<i32>)> = sqlx::query_as(
        "SELECT m.name, m.description, m.max_concurrency FROM models m
         JOIN upstreams u ON u.id = m.upstream_id
         WHERE m.enabled AND u.enabled AND ($2 OR m.visibility = 'all' OR EXISTS (
            SELECT 1 FROM model_groups mg JOIN user_groups ug ON ug.group_id = mg.group_id
            WHERE mg.model_id = m.id AND ug.user_id = $1))
         ORDER BY m.sort_order, m.name",
    )
    .bind(user.id)
    .bind(user.is_admin())
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(n, d, c)| json!({ "name": n, "description": d, "max_concurrency": c }))
        .collect::<Vec<_>>())))
}

pub async fn my_keys(State(st): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<KeyView>>> {
    let keys: Vec<KeyView> = sqlx::query_as(
        "SELECT id, name, prefix, kind, created_at, last_used_at, expires_at, revoked_at
         FROM api_keys WHERE user_id = $1 ORDER BY revoked_at NULLS FIRST, created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(keys))
}

#[derive(Deserialize)]
pub struct NewKey {
    pub name: String,
    pub expires_days: Option<i32>,
}

pub async fn create_key_for(
    st: &AppState,
    actor: &CurrentUser,
    owner: Uuid,
    name: &str,
    kind: &str,
    expires_days: Option<i32>,
) -> ApiResult<Value> {
    let name = name.trim();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::BadRequest("give the key a name (up to 80 characters)".into()));
    }
    let active: (i64,) = sqlx::query_as(
        "SELECT count(*) FROM api_keys WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(owner)
    .fetch_one(&st.db)
    .await?;
    if active.0 >= 10 {
        return Err(ApiError::Conflict("a user can have at most 10 active keys".into()));
    }
    let (secret, prefix, hash) = new_api_key();
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO api_keys (user_id, name, prefix, key_hash, kind, expires_at)
         VALUES ($1, $2, $3, $4, $5,
           CASE WHEN $6::int IS NULL THEN NULL ELSE now() + make_interval(days => $6::int) END)
         RETURNING id",
    )
    .bind(owner)
    .bind(name)
    .bind(&prefix)
    .bind(&hash)
    .bind(kind)
    .bind(expires_days.filter(|d| *d > 0))
    .fetch_one(&st.db)
    .await?;
    audit(st, Some(actor), "key.create", name, json!({ "key_id": id, "owner": owner, "kind": kind })).await;
    Ok(json!({ "id": id, "secret": secret, "prefix": prefix }))
}

pub async fn create_my_key(
    State(st): State<AppState>,
    user: CurrentUser,
    Json(req): Json<NewKey>,
) -> ApiResult<Json<Value>> {
    create_key_for(&st, &user, user.id, &req.name, "personal", req.expires_days)
        .await
        .map(Json)
}

pub async fn revoke_my_key(
    State(st): State<AppState>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let res = sqlx::query(
        "UPDATE api_keys SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(id)
    .bind(user.id)
    .execute(&st.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound("key not found".into()));
    }
    audit(&st, Some(&user), "key.revoke", &id.to_string(), json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

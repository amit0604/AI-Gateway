//! Usage and engagement analytics, computed from the request log.

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::ApiResult;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct RangeQ {
    /// Days back from now; 0 = all time.
    pub days: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Totals {
    requests: i64,
    prompt_tokens: i64,
    completion_tokens: i64,
    users: i64,
    chats: i64,
    errors: i64,
    ttft_p50: f64,
    ttft_p95: f64,
}

const TOTALS_SQL: &str = "SELECT count(*)::bigint AS requests,
    COALESCE(sum(prompt_tokens), 0)::bigint AS prompt_tokens,
    COALESCE(sum(completion_tokens), 0)::bigint AS completion_tokens,
    count(DISTINCT user_id)::bigint AS users,
    count(DISTINCT chat_id)::bigint AS chats,
    count(*) FILTER (WHERE status >= 400)::bigint AS errors,
    COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY ttft_ms), 0)::float8 AS ttft_p50,
    COALESCE(percentile_cont(0.95) WITHIN GROUP (ORDER BY ttft_ms), 0)::float8 AS ttft_p95
  FROM request_log WHERE ts >= $1 AND ts < $2";

#[derive(Serialize, sqlx::FromRow)]
struct DailyModel {
    day: String,
    model: String,
    requests: i64,
    tokens: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct DailyUsers {
    day: String,
    users: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct ModelStat {
    model: String,
    requests: i64,
    tokens: i64,
    users: i64,
    errors: i64,
    ttft_p50: f64,
    speed_p50: f64,
}

#[derive(Serialize, sqlx::FromRow)]
struct UserStat {
    user_id: Uuid,
    username: String,
    display_name: String,
    requests: i64,
    tokens: i64,
    chats: i64,
    last_ts: DateTime<Utc>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ClientStat {
    client: String,
    requests: i64,
    tokens: i64,
    users: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct HeatCell {
    dow: i32,
    hour: i32,
    requests: i64,
}

fn bounds(days: i64) -> (DateTime<Utc>, DateTime<Utc>, Option<(DateTime<Utc>, DateTime<Utc>)>) {
    let now = Utc::now() + Duration::seconds(1);
    if days <= 0 {
        (DateTime::<Utc>::from_timestamp(0, 0).unwrap(), now, None)
    } else {
        let start = now - Duration::days(days);
        (start, now, Some((start - Duration::days(days), start)))
    }
}

const SPEED_SQL: &str = "COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY
      completion_tokens::float8 * 1000 / NULLIF(latency_ms - COALESCE(ttft_ms, 0), 0))
      FILTER (WHERE stream AND completion_tokens >= 20 AND status < 400), 0)::float8";

pub async fn overview(
    State(st): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<RangeQ>,
) -> ApiResult<Json<Value>> {
    let days = q.days.unwrap_or(30);
    let (start, end, prev) = bounds(days);
    let tz = &st.cfg.timezone;
    let db = &st.db;

    let totals: Totals = sqlx::query_as(TOTALS_SQL).bind(start).bind(end).fetch_one(db).await?;
    let prev_totals: Option<Totals> = match prev {
        Some((ps, pe)) => Some(sqlx::query_as(TOTALS_SQL).bind(ps).bind(pe).fetch_one(db).await?),
        None => None,
    };

    let daily: Vec<DailyModel> = sqlx::query_as(
        "SELECT to_char(date_trunc('day', ts AT TIME ZONE $3), 'YYYY-MM-DD') AS day, model,
                count(*)::bigint AS requests,
                COALESCE(sum(prompt_tokens + completion_tokens), 0)::bigint AS tokens
         FROM request_log WHERE ts >= $1 AND ts < $2 GROUP BY 1, 2 ORDER BY 1, 2",
    )
    .bind(start)
    .bind(end)
    .bind(tz)
    .fetch_all(db)
    .await?;

    let daily_users: Vec<DailyUsers> = sqlx::query_as(
        "SELECT to_char(date_trunc('day', ts AT TIME ZONE $3), 'YYYY-MM-DD') AS day,
                count(DISTINCT user_id)::bigint AS users
         FROM request_log WHERE ts >= $1 AND ts < $2 GROUP BY 1 ORDER BY 1",
    )
    .bind(start)
    .bind(end)
    .bind(tz)
    .fetch_all(db)
    .await?;

    let by_model: Vec<ModelStat> = sqlx::query_as(&format!(
        "SELECT model, count(*)::bigint AS requests,
                COALESCE(sum(prompt_tokens + completion_tokens), 0)::bigint AS tokens,
                count(DISTINCT user_id)::bigint AS users,
                count(*) FILTER (WHERE status >= 400)::bigint AS errors,
                COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY ttft_ms), 0)::float8 AS ttft_p50,
                {SPEED_SQL} AS speed_p50
         FROM request_log WHERE ts >= $1 AND ts < $2 GROUP BY model ORDER BY tokens DESC"
    ))
    .bind(start)
    .bind(end)
    .fetch_all(db)
    .await?;

    let by_user: Vec<UserStat> = sqlx::query_as(
        "SELECT u.id AS user_id, u.username, u.display_name, count(*)::bigint AS requests,
                COALESCE(sum(r.prompt_tokens + r.completion_tokens), 0)::bigint AS tokens,
                count(DISTINCT r.chat_id)::bigint AS chats, max(r.ts) AS last_ts
         FROM request_log r JOIN users u ON u.id = r.user_id
         WHERE r.ts >= $1 AND r.ts < $2
         GROUP BY u.id ORDER BY requests DESC LIMIT 100",
    )
    .bind(start)
    .bind(end)
    .fetch_all(db)
    .await?;

    let by_client: Vec<ClientStat> = sqlx::query_as(
        "SELECT client, count(*)::bigint AS requests,
                COALESCE(sum(prompt_tokens + completion_tokens), 0)::bigint AS tokens,
                count(DISTINCT user_id)::bigint AS users
         FROM request_log WHERE ts >= $1 AND ts < $2 GROUP BY client ORDER BY requests DESC",
    )
    .bind(start)
    .bind(end)
    .fetch_all(db)
    .await?;

    let heatmap: Vec<HeatCell> = sqlx::query_as(
        "SELECT extract(isodow FROM ts AT TIME ZONE $3)::int AS dow,
                extract(hour FROM ts AT TIME ZONE $3)::int AS hour,
                count(*)::bigint AS requests
         FROM request_log WHERE ts >= $1 AND ts < $2 GROUP BY 1, 2",
    )
    .bind(start)
    .bind(end)
    .bind(tz)
    .fetch_all(db)
    .await?;

    let eng: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM users WHERE active)::bigint,
           (SELECT count(DISTINCT user_id) FROM request_log
              WHERE ts >= date_trunc('day', now() AT TIME ZONE $3) AT TIME ZONE $3)::bigint,
           (SELECT count(DISTINCT user_id) FROM request_log WHERE ts >= now() - interval '7 days')::bigint,
           (SELECT count(DISTINCT user_id) FROM request_log WHERE ts >= now() - interval '30 days')::bigint,
           (SELECT count(*) FROM users WHERE created_at >= $1)::bigint,
           (SELECT count(*) FROM users WHERE active AND last_active_at IS NOT NULL
              AND last_active_at < now() - interval '30 days')::bigint",
    )
    .bind(start)
    .bind(end)
    .bind(tz)
    .fetch_one(db)
    .await?;

    Ok(Json(json!({
        "days": days,
        "totals": totals,
        "prev_totals": prev_totals,
        "daily": daily,
        "daily_users": daily_users,
        "by_model": by_model,
        "by_user": by_user,
        "by_client": by_client,
        "heatmap": heatmap,
        "engagement": {
            "total_users": eng.0, "dau": eng.1, "wau": eng.2, "mau": eng.3,
            "new_users": eng.4, "dormant_users": eng.5,
        },
    })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct RequestRow {
    id: i64,
    ts: DateTime<Utc>,
    user_id: Option<Uuid>,
    username: Option<String>,
    display_name: Option<String>,
    model: String,
    upstream_model: String,
    client: String,
    endpoint: String,
    status: i32,
    prompt_tokens: i32,
    completion_tokens: i32,
    latency_ms: i32,
    ttft_ms: Option<i32>,
    stream: bool,
    error: Option<String>,
}

const REQUEST_COLS: &str = "r.id, r.ts, r.user_id, u.username, u.display_name, r.model, r.upstream_model,
    r.client, r.endpoint, r.status, r.prompt_tokens, r.completion_tokens, r.latency_ms, r.ttft_ms,
    r.stream, r.error";

pub async fn user_usage(st: &AppState, user: Uuid, days: i32) -> ApiResult<Value> {
    let tz = &st.cfg.timezone;
    let start = Utc::now() - Duration::days(days as i64);
    let daily: Vec<DailyModel> = sqlx::query_as(
        "SELECT to_char(date_trunc('day', ts AT TIME ZONE $3), 'YYYY-MM-DD') AS day, model,
                count(*)::bigint AS requests,
                COALESCE(sum(prompt_tokens + completion_tokens), 0)::bigint AS tokens
         FROM request_log WHERE user_id = $1 AND ts >= $2 GROUP BY 1, 2 ORDER BY 1, 2",
    )
    .bind(user)
    .bind(start)
    .bind(tz)
    .fetch_all(&st.db)
    .await?;
    let by_client: Vec<ClientStat> = sqlx::query_as(
        "SELECT client, count(*)::bigint AS requests,
                COALESCE(sum(prompt_tokens + completion_tokens), 0)::bigint AS tokens,
                1::bigint AS users
         FROM request_log WHERE user_id = $1 AND ts >= $2 GROUP BY client ORDER BY requests DESC",
    )
    .bind(user)
    .bind(start)
    .fetch_all(&st.db)
    .await?;
    let recent: Vec<RequestRow> = sqlx::query_as(&format!(
        "SELECT {REQUEST_COLS} FROM request_log r LEFT JOIN users u ON u.id = r.user_id
         WHERE r.user_id = $1 ORDER BY r.id DESC LIMIT 25"
    ))
    .bind(user)
    .fetch_all(&st.db)
    .await?;
    Ok(json!({ "days": days, "daily": daily, "by_client": by_client, "recent": recent }))
}

#[derive(Deserialize)]
pub struct RequestsQ {
    pub user_id: Option<Uuid>,
    pub model: Option<String>,
    pub client: Option<String>,
    pub errors_only: Option<bool>,
    pub before_id: Option<i64>,
    pub limit: Option<i64>,
}

pub async fn requests(
    State(st): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<RequestsQ>,
) -> ApiResult<Json<Vec<RequestRow>>> {
    let rows: Vec<RequestRow> = sqlx::query_as(&format!(
        "SELECT {REQUEST_COLS} FROM request_log r LEFT JOIN users u ON u.id = r.user_id
         WHERE ($1::uuid IS NULL OR r.user_id = $1)
           AND ($2::text IS NULL OR r.model = $2)
           AND ($3::text IS NULL OR r.client = $3)
           AND (NOT $4 OR r.status >= 400)
           AND ($5::bigint IS NULL OR r.id < $5)
         ORDER BY r.id DESC LIMIT $6"
    ))
    .bind(q.user_id)
    .bind(q.model.filter(|s| !s.is_empty()))
    .bind(q.client.filter(|s| !s.is_empty()))
    .bind(q.errors_only.unwrap_or(false))
    .bind(q.before_id)
    .bind(q.limit.unwrap_or(100).clamp(1, 500))
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

pub async fn live(State(st): State<AppState>, _admin: AdminUser) -> ApiResult<Json<Value>> {
    let last: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint, COALESCE(sum(completion_tokens), 0)::bigint,
                count(DISTINCT user_id)::bigint
         FROM request_log WHERE ts >= now() - interval '5 minutes'",
    )
    .fetch_one(&st.db)
    .await?;
    Ok(Json(json!({
        "models": st.limits.live(),
        "last5m": { "requests": last.0, "completion_tokens": last.1, "users": last.2 },
    })))
}

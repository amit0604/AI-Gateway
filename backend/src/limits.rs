//! In-memory rate limiting, per-model concurrency and live counters, plus
//! quota resolution against the request log.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};

#[derive(Default)]
pub struct Limits {
    rpm: DashMap<Uuid, VecDeque<Instant>>,
    sems: DashMap<String, (i32, Arc<Semaphore>)>,
    inflight: DashMap<String, Arc<AtomicI64>>,
    waiting: DashMap<String, Arc<AtomicI64>>,
}

/// Decrements the in-flight counter for a model when dropped.
pub struct InflightGuard {
    counter: Arc<AtomicI64>,
    _permit: Option<OwnedSemaphorePermit>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Limits {
    /// Sliding one-minute window. Returns false when the user is over the limit.
    pub fn check_rpm(&self, user: Uuid, limit: Option<i32>) -> bool {
        let Some(limit) = limit else { return true };
        let now = Instant::now();
        let mut q = self.rpm.entry(user).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
            q.pop_front();
        }
        if q.len() as i32 >= limit {
            return false;
        }
        q.push_back(now);
        true
    }

    fn counter(map: &DashMap<String, Arc<AtomicI64>>, model: &str) -> Arc<AtomicI64> {
        map.entry(model.to_string()).or_default().clone()
    }

    /// Waits for a slot on a model with a concurrency limit, then counts the
    /// request as in flight until the guard is dropped.
    pub async fn enter(
        &self,
        model: &str,
        max: Option<i32>,
        timeout: Duration,
    ) -> ApiResult<InflightGuard> {
        let permit = match max {
            Some(max) if max > 0 => {
                let sem = {
                    let mut e = self
                        .sems
                        .entry(model.to_string())
                        .or_insert_with(|| (max, Arc::new(Semaphore::new(max as usize))));
                    if e.0 != max {
                        *e = (max, Arc::new(Semaphore::new(max as usize)));
                    }
                    e.1.clone()
                };
                let waiting = Self::counter(&self.waiting, model);
                waiting.fetch_add(1, Ordering::Relaxed);
                let res = tokio::time::timeout(timeout, sem.acquire_owned()).await;
                waiting.fetch_sub(1, Ordering::Relaxed);
                match res {
                    Ok(Ok(p)) => Some(p),
                    _ => {
                        return Err(ApiError::TooMany(format!(
                            "model '{model}' is busy, try again in a minute"
                        )))
                    }
                }
            }
            _ => None,
        };
        let counter = Self::counter(&self.inflight, model);
        counter.fetch_add(1, Ordering::Relaxed);
        Ok(InflightGuard { counter, _permit: permit })
    }

    pub fn live(&self) -> Vec<LiveModel> {
        let mut out: Vec<LiveModel> = self
            .inflight
            .iter()
            .map(|e| LiveModel {
                model: e.key().clone(),
                inflight: e.value().load(Ordering::Relaxed),
                waiting: self
                    .waiting
                    .get(e.key())
                    .map(|w| w.load(Ordering::Relaxed))
                    .unwrap_or(0),
            })
            .collect();
        out.sort_by(|a, b| a.model.cmp(&b.model));
        out
    }
}

#[derive(Serialize)]
pub struct LiveModel {
    pub model: String,
    pub inflight: i64,
    pub waiting: i64,
}

#[derive(Clone, Debug, Default, Serialize, sqlx::FromRow)]
pub struct Policy {
    pub tokens_per_day: Option<i64>,
    pub tokens_per_month: Option<i64>,
    pub requests_per_minute: Option<i32>,
}

#[derive(Serialize)]
pub struct EffectiveQuota {
    pub policy: Policy,
    /// Where the policy came from: "user", "group" or "default".
    pub source: &'static str,
    pub used_today: i64,
    pub used_month: i64,
}

/// User override wins outright. Otherwise the most generous of the user's
/// group policies applies, field by field (no limit beats any number).
/// Otherwise the default policy.
pub async fn effective_policy(db: &PgPool, user: Uuid) -> sqlx::Result<(Policy, &'static str)> {
    let user_p: Option<Policy> = sqlx::query_as(
        "SELECT tokens_per_day, tokens_per_month, requests_per_minute
         FROM quota_policies WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(db)
    .await?;
    if let Some(p) = user_p {
        return Ok((p, "user"));
    }

    let groups: Vec<Policy> = sqlx::query_as(
        "SELECT q.tokens_per_day, q.tokens_per_month, q.requests_per_minute
         FROM quota_policies q JOIN user_groups ug ON ug.group_id = q.group_id
         WHERE ug.user_id = $1",
    )
    .bind(user)
    .fetch_all(db)
    .await?;
    if !groups.is_empty() {
        fn most<T: Ord + Copy>(vals: impl Iterator<Item = Option<T>>) -> Option<T> {
            let mut best: Option<T> = None;
            for v in vals {
                match v {
                    None => return None,
                    Some(x) => best = Some(best.map_or(x, |b| b.max(x))),
                }
            }
            best
        }
        let p = Policy {
            tokens_per_day: most(groups.iter().map(|g| g.tokens_per_day)),
            tokens_per_month: most(groups.iter().map(|g| g.tokens_per_month)),
            requests_per_minute: most(groups.iter().map(|g| g.requests_per_minute)),
        };
        return Ok((p, "group"));
    }

    let p: Option<Policy> = sqlx::query_as(
        "SELECT tokens_per_day, tokens_per_month, requests_per_minute
         FROM quota_policies WHERE scope = 'default'",
    )
    .fetch_optional(db)
    .await?;
    Ok((p.unwrap_or_default(), "default"))
}

/// Tokens used today and this calendar month, in the portal's time zone.
pub async fn usage(db: &PgPool, tz: &str, user: Uuid) -> sqlx::Result<(i64, i64)> {
    let row: (i64, i64) = sqlx::query_as(
        "WITH b AS (
            SELECT date_trunc('day', now() AT TIME ZONE $2) AT TIME ZONE $2 AS day_start,
                   date_trunc('month', now() AT TIME ZONE $2) AT TIME ZONE $2 AS month_start)
         SELECT
           COALESCE(SUM(prompt_tokens + completion_tokens) FILTER (WHERE ts >= b.day_start), 0)::bigint,
           COALESCE(SUM(prompt_tokens + completion_tokens), 0)::bigint
         FROM b LEFT JOIN request_log r ON r.user_id = $1 AND r.ts >= b.month_start",
    )
    .bind(user)
    .bind(tz)
    .fetch_one(db)
    .await?;
    Ok(row)
}

pub async fn effective_quota(db: &PgPool, tz: &str, user: Uuid) -> sqlx::Result<EffectiveQuota> {
    let (policy, source) = effective_policy(db, user).await?;
    let (used_today, used_month) = usage(db, tz, user).await?;
    Ok(EffectiveQuota { policy, source, used_today, used_month })
}

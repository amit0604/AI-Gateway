//! Portal login (local, AD, Keycloak), sessions, the bootstrap admin, and the
//! request extractors that guard the portal API.

use axum::extract::{FromRequestParts, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::response::{AppendHeaders, IntoResponse};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::ldap::{self, LdapOutcome};
use crate::settings::{self, GeneralSettings, LdapSettings, OidcSettings};
use crate::state::AppState;
use crate::util::{hash_password, random_string, sha256_hex, verify_password};

pub const COOKIE_NAME: &str = "aip_session";

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub struct CurrentUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: String,
    pub source: String,
    pub must_change_password: bool,
}

impl CurrentUser {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

/// Any signed-in user, including one who still has to change their password.
pub struct SessionUser(pub CurrentUser);
/// An admin who has finished the first-login password change.
pub struct AdminUser(pub CurrentUser);

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

impl FromRequestParts<AppState> for SessionUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let token = cookie_value(&parts.headers, COOKIE_NAME)
            .ok_or_else(|| ApiError::Unauthorized("not signed in".into()))?;
        let user: Option<CurrentUser> = sqlx::query_as(
            "SELECT u.id, u.username, u.display_name, u.email, u.role, u.source, u.must_change_password
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.active",
        )
        .bind(sha256_hex(&token))
        .fetch_optional(&st.db)
        .await?;
        user.map(SessionUser)
            .ok_or_else(|| ApiError::Unauthorized("session expired".into()))
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let SessionUser(u) = SessionUser::from_request_parts(parts, st).await?;
        if u.must_change_password {
            return Err(ApiError::Forbidden("password_change_required".into()));
        }
        Ok(u)
    }
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Self::Rejection> {
        let u = CurrentUser::from_request_parts(parts, st).await?;
        if !u.is_admin() {
            return Err(ApiError::Forbidden("admins only".into()));
        }
        Ok(AdminUser(u))
    }
}

pub async fn audit(
    st: &AppState,
    actor: Option<&CurrentUser>,
    action: &str,
    target: &str,
    details: serde_json::Value,
) {
    let res = sqlx::query(
        "INSERT INTO audit_log (actor_id, actor_name, action, target, details)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor.map(|a| a.id))
    .bind(actor.map(|a| a.username.clone()).unwrap_or_default())
    .bind(action)
    .bind(target)
    .bind(details)
    .execute(&st.db)
    .await;
    if let Err(e) = res {
        tracing::warn!("audit write failed: {e}");
    }
}

/// Creates the default `admin` / `admin` account when the portal has no users.
/// The password must be changed at first login.
pub async fn bootstrap_admin(db: &PgPool) -> anyhow::Result<()> {
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM users").fetch_one(db).await?;
    if count > 0 {
        return Ok(());
    }
    let username = std::env::var("INITIAL_ADMIN_USERNAME").unwrap_or_else(|_| "admin".into());
    let password = std::env::var("INITIAL_ADMIN_PASSWORD").unwrap_or_else(|_| "admin".into());
    sqlx::query(
        "INSERT INTO users (username, display_name, role, source, password_hash, must_change_password)
         VALUES ($1, 'Administrator', 'admin', 'local', $2, TRUE)",
    )
    .bind(username.to_lowercase())
    .bind(hash_password(&password)?)
    .execute(db)
    .await?;
    tracing::warn!("created default admin account '{username}'; change its password at first login");
    Ok(())
}

/// Replaces the user's memberships from one directory source and creates
/// missing groups. Groups from other sources are left alone.
pub async fn sync_groups(db: &PgPool, user: Uuid, source: &str, names: &[String]) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "DELETE FROM user_groups ug USING groups g
         WHERE ug.group_id = g.id AND ug.user_id = $1 AND g.source = $2",
    )
    .bind(user)
    .bind(source)
    .execute(&mut *tx)
    .await?;
    for name in names {
        let (gid,): (Uuid,) = sqlx::query_as(
            "INSERT INTO groups (name, source) VALUES ($1, $2)
             ON CONFLICT (name) DO UPDATE SET name = EXCLUDED.name RETURNING id",
        )
        .bind(name)
        .bind(source)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(user)
            .bind(gid)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// Creates or updates a user signing in through AD or Keycloak.
pub async fn upsert_directory_user(
    db: &PgPool,
    source: &str,
    username: &str,
    display_name: &str,
    email: Option<&str>,
    make_admin: bool,
) -> ApiResult<Uuid> {
    let existing: Option<(String,)> = sqlx::query_as("SELECT source FROM users WHERE username = $1")
        .bind(username)
        .fetch_optional(db)
        .await?;
    if existing.is_some_and(|(s,)| s == "local") {
        // A directory login must never take over a local account of the same name.
        return Err(ApiError::Conflict(format!(
            "a local account named '{username}' already exists"
        )));
    }
    let row: (Uuid, bool) = sqlx::query_as(
        "INSERT INTO users (username, display_name, email, role, source, last_login_at)
         VALUES ($1, $2, $3, CASE WHEN $4 THEN 'admin' ELSE 'user' END, $5, now())
         ON CONFLICT (username) DO UPDATE SET
            display_name = CASE WHEN EXCLUDED.display_name = '' THEN users.display_name ELSE EXCLUDED.display_name END,
            email = COALESCE(EXCLUDED.email, users.email),
            role = CASE WHEN $4 THEN 'admin' ELSE users.role END,
            source = EXCLUDED.source,
            last_login_at = now()
         RETURNING id, active",
    )
    .bind(username)
    .bind(display_name)
    .bind(email)
    .bind(make_admin)
    .bind(source)
    .fetch_one(db)
    .await?;
    if !row.1 {
        return Err(ApiError::Forbidden("this account is disabled".into()));
    }
    Ok(row.0)
}

/// Starts a session and returns the Set-Cookie header value.
pub async fn create_session(st: &AppState, user_id: Uuid) -> ApiResult<String> {
    let general: GeneralSettings = settings::load(&st.db, "general").await;
    let days = general.session_days.clamp(1, 90);
    let token = random_string(48);
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at)
         VALUES ($1, $2, now() + make_interval(days => $3::int))",
    )
    .bind(sha256_hex(&token))
    .bind(user_id)
    .bind(days as i32)
    .execute(&st.db)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE expires_at < now()")
        .execute(&st.db)
        .await
        .ok();
    let secure = if st.cfg.cookie_secure { "; Secure" } else { "" };
    Ok(format!(
        "{COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{secure}",
        days * 86400
    ))
}

pub async fn load_user(db: &PgPool, id: Uuid) -> sqlx::Result<CurrentUser> {
    sqlx::query_as(
        "SELECT id, username, display_name, email, role, source, must_change_password
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await
}

#[derive(Deserialize)]
pub struct LoginReq {
    username: String,
    password: String,
}

pub async fn login(State(st): State<AppState>, Json(req): Json<LoginReq>) -> ApiResult<impl IntoResponse> {
    let username = req.username.trim().to_lowercase();
    if username.is_empty() || req.password.is_empty() {
        return Err(ApiError::BadRequest("username and password are required".into()));
    }
    let bad = || ApiError::Unauthorized("wrong username or password".into());

    // Local accounts (the default admin, break-glass accounts) first.
    let local: Option<(Uuid, Option<String>, bool)> = sqlx::query_as(
        "SELECT id, password_hash, active FROM users WHERE username = $1 AND source = 'local'",
    )
    .bind(&username)
    .fetch_optional(&st.db)
    .await?;

    let user_id = if let Some((id, hash, active)) = local {
        if !hash.as_deref().is_some_and(|h| verify_password(&req.password, h)) {
            return Err(bad());
        }
        if !active {
            return Err(ApiError::Forbidden("this account is disabled".into()));
        }
        sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
            .bind(id)
            .execute(&st.db)
            .await?;
        id
    } else {
        let s: LdapSettings = settings::load(&st.db, "ldap").await;
        if !s.enabled {
            return Err(bad());
        }
        let outcome = match ldap::authenticate(&s, &username, &req.password).await {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!("ldap error for '{username}': {e:#}");
                audit(&st, None, "login_failed", &username, json!({ "method": "ldap", "reason": format!("{e:#}") })).await;
                return Err(ApiError::Upstream(
                    "sign-in through the directory failed; an admin should check Settings > LDAP".into(),
                ));
            }
        };
        let u = match outcome {
            LdapOutcome::Ok(u) => u,
            LdapOutcome::Rejected(reason) => {
                tracing::warn!("ldap sign-in refused for '{username}': {reason}");
                audit(&st, None, "login_failed", &username, json!({ "method": "ldap", "reason": reason })).await;
                return Err(bad());
            }
        };
        let is_admin = !s.admin_group.is_empty()
            && u.groups.iter().any(|g| g.eq_ignore_ascii_case(&s.admin_group));
        let id = upsert_directory_user(&st.db, "ldap", &u.username, &u.display_name, u.email.as_deref(), is_admin)
            .await?;
        let groups: Vec<String> = u
            .groups
            .into_iter()
            .filter(|g| s.group_prefix.is_empty() || g.starts_with(&s.group_prefix))
            .collect();
        sync_groups(&st.db, id, "ldap", &groups).await?;
        id
    };

    let cookie = create_session(&st, user_id).await?;
    let user = load_user(&st.db, user_id).await?;
    audit(&st, Some(&user), "login", &user.username, json!({ "method": user.source })).await;
    Ok((AppendHeaders([(SET_COOKIE, cookie)]), Json(user)))
}

pub async fn logout(State(st): State<AppState>, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    if let Some(t) = cookie_value(&headers, COOKIE_NAME) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(sha256_hex(&t))
            .execute(&st.db)
            .await?;
    }
    let cookie = format!("{COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    Ok((AppendHeaders([(SET_COOKIE, cookie)]), Json(json!({ "ok": true }))))
}

pub async fn session(SessionUser(u): SessionUser) -> Json<CurrentUser> {
    Json(u)
}

#[derive(Deserialize)]
pub struct ChangePassword {
    current: String,
    new: String,
}

pub fn check_password_strength(pw: &str) -> ApiResult<()> {
    let classes = [
        pw.chars().any(|c| c.is_lowercase()),
        pw.chars().any(|c| c.is_uppercase()),
        pw.chars().any(|c| c.is_ascii_digit()),
        pw.chars().any(|c| !c.is_alphanumeric()),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if pw.chars().count() < 10 || classes < 3 {
        return Err(ApiError::BadRequest(
            "use at least 10 characters with three of: lowercase, uppercase, digits, symbols".into(),
        ));
    }
    Ok(())
}

pub async fn change_password(
    State(st): State<AppState>,
    SessionUser(u): SessionUser,
    Json(req): Json<ChangePassword>,
) -> ApiResult<Json<CurrentUser>> {
    if u.source != "local" {
        return Err(ApiError::BadRequest("change your password in the directory, not here".into()));
    }
    let (hash,): (Option<String>,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = $1")
        .bind(u.id)
        .fetch_one(&st.db)
        .await?;
    if !hash.as_deref().is_some_and(|h| verify_password(&req.current, h)) {
        return Err(ApiError::BadRequest("the current password is wrong".into()));
    }
    if req.new == req.current || req.new.eq_ignore_ascii_case(&u.username) {
        return Err(ApiError::BadRequest("choose a different password".into()));
    }
    check_password_strength(&req.new)?;
    sqlx::query("UPDATE users SET password_hash = $2, must_change_password = FALSE WHERE id = $1")
        .bind(u.id)
        .bind(hash_password(&req.new)?)
        .execute(&st.db)
        .await?;
    audit(&st, Some(&u), "password.change", &u.username, json!({})).await;
    Ok(Json(load_user(&st.db, u.id).await?))
}

pub async fn auth_config(State(st): State<AppState>) -> Json<serde_json::Value> {
    let l: LdapSettings = settings::load(&st.db, "ldap").await;
    let o: OidcSettings = settings::load(&st.db, "oidc").await;
    Json(json!({
        "ldap": { "enabled": l.enabled, "label": l.label },
        "oidc": { "enabled": o.enabled, "label": o.label },
    }))
}

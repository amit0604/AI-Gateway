//! AI Portal: an OpenAI- and Ollama-compatible gateway with per-user keys,
//! quotas and usage analytics, plus the management portal on top of it.

mod admin;
mod analytics;
mod auth;
mod crypto;
mod error;
mod gateway;
mod ldap;
mod limits;
mod me;
mod oidc;
mod settings;
mod state;
mod util;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post, put};
use axum::Router;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use tower_http::services::{ServeDir, ServeFile};

use crate::settings::{GeneralSettings, LdapSettings, OidcSettings};
use crate::state::{AppState, Config};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn env_bool(name: &str) -> Option<bool> {
    env(name).map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// First start only: copies settings from environment variables into the
/// database. After that the portal's Settings pages are the source of truth.
async fn seed_from_env(db: &PgPool) -> anyhow::Result<()> {
    if !settings::exists(db, "general").await? {
        let mut g = GeneralSettings::default();
        if let Some(v) = env("AIP_PORTAL_URL") {
            g.portal_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = env("AIP_RETENTION_DAYS").and_then(|v| v.parse().ok()) {
            g.retention_days = v;
        }
        settings::save(db, "general", &g).await?;
    }
    if !settings::exists(db, "ldap").await? {
        let mut l = LdapSettings::default();
        if let Some(host) = env("LDAP_HOST") {
            l.host = host;
            l.enabled = env_bool("LDAP_ENABLED").unwrap_or(true);
        }
        if let Some(v) = env("LDAP_LABEL") { l.label = v; }
        if let Some(v) = env("LDAP_PORT").and_then(|v| v.parse().ok()) { l.port = v; }
        if let Some(v) = env_bool("LDAP_TLS") { l.use_tls = v; }
        if let Some(v) = env("LDAP_APP_DN") { l.app_dn = v; }
        if let Some(v) = env("LDAP_APP_PASSWORD") { l.app_password = v; }
        if let Some(v) = env("LDAP_SEARCH_BASE") { l.search_base = v; }
        if let Some(v) = env("LDAP_ATTR_USERNAME") { l.attr_username = v; }
        if let Some(v) = env("LDAP_ATTR_MAIL") { l.attr_mail = v; }
        if let Some(v) = env("LDAP_SEARCH_FILTER") { l.search_filter = v; }
        if let Some(v) = env("LDAP_ADMIN_GROUP") { l.admin_group = v; }
        if let Some(v) = env("LDAP_GROUP_PREFIX") { l.group_prefix = v; }
        settings::save(db, "ldap", &l).await?;
    }
    if !settings::exists(db, "oidc").await? {
        let mut o = OidcSettings::default();
        if let Some(v) = env("OIDC_ISSUER") {
            o.issuer_url = v.trim_end_matches('/').to_string();
            o.enabled = env_bool("OIDC_ENABLED").unwrap_or(true);
        }
        if let Some(v) = env("OIDC_LABEL") { o.label = v; }
        if let Some(v) = env("OIDC_CLIENT_ID") { o.client_id = v; }
        if let Some(v) = env("OIDC_CLIENT_SECRET") { o.client_secret = v; }
        if let Some(v) = env("OIDC_SCOPES") { o.scopes = v; }
        if let Some(v) = env("OIDC_USERNAME_CLAIM") { o.username_claim = v; }
        if let Some(v) = env("OIDC_ADMIN_ROLE") { o.admin_role = v; }
        if let Some(v) = env("OIDC_GROUP_PREFIX") { o.group_prefix = v; }
        if let Some(v) = env_bool("OIDC_TLS_INSECURE") { o.tls_insecure = v; }
        settings::save(db, "oidc", &o).await?;
    }
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM upstreams").fetch_one(db).await?;
    if n == 0 {
        if let Some(url) = env("AI_BASE_URL") {
            let kind = env("AI_PROVIDER").unwrap_or_else(|| "openai".into()).to_lowercase();
            let kind = if kind == "ollama" { "ollama" } else { "openai" };
            sqlx::query("INSERT INTO upstreams (name, kind, base_url, api_key) VALUES ($1, $2, $3, $4)")
                .bind(env("AI_CONNECTION_NAME").unwrap_or_else(|| "OLLA".into()))
                .bind(kind)
                .bind(url.trim_end_matches('/'))
                .bind(env("AI_API_KEY").map(|k| crypto::seal(&k)))
                .execute(db)
                .await?;
            tracing::info!("added AI connection {url} ({kind}) from AI_BASE_URL");
        }
    }
    Ok(())
}

async fn retention_loop(db: PgPool) {
    loop {
        let g: GeneralSettings = settings::load(&db, "general").await;
        if g.retention_days > 0 {
            match sqlx::query("DELETE FROM request_log WHERE ts < now() - make_interval(days => $1::int)")
                .bind(g.retention_days as i32)
                .execute(&db)
                .await
            {
                Ok(r) if r.rows_affected() > 0 => {
                    tracing::info!("retention: removed {} old request log rows", r.rows_affected())
                }
                Err(e) => tracing::warn!("retention: {e}"),
                _ => {}
            }
        }
        sqlx::query("DELETE FROM sessions WHERE expires_at < now()").execute(&db).await.ok();
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

async fn connect(url: &str) -> anyhow::Result<PgPool> {
    let mut last = None;
    for attempt in 1..=30 {
        match PgPoolOptions::new()
            .max_connections(20)
            .acquire_timeout(Duration::from_secs(10))
            .connect(url)
            .await
        {
            Ok(p) => return Ok(p),
            Err(e) => {
                tracing::warn!("database not ready (attempt {attempt}): {e}");
                last = Some(e);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    Err(last.map(Into::into).unwrap_or_else(|| anyhow::anyhow!("database unreachable")))
}

fn router(st: AppState) -> Router {
    let gateway = Router::new()
        .route("/v1/models", get(gateway::list_models))
        .route("/v1/chat/completions", post(gateway::chat_completions))
        .route("/v1/completions", post(gateway::completions))
        .route("/v1/embeddings", post(gateway::embeddings))
        .route("/ollama", get(gateway::ollama_root).head(gateway::ollama_root))
        .route("/ollama/", get(gateway::ollama_root).head(gateway::ollama_root))
        .route("/ollama/api/version", get(gateway::ollama_version))
        .route("/ollama/api/tags", get(gateway::ollama_tags))
        .route("/ollama/api/ps", get(gateway::ollama_ps))
        .route("/ollama/api/show", post(gateway::ollama_show))
        .route("/ollama/api/chat", post(gateway::ollama_chat))
        .route("/ollama/api/generate", post(gateway::ollama_generate))
        .route("/ollama/api/embed", post(gateway::ollama_embed))
        .route("/ollama/api/embeddings", post(gateway::ollama_embeddings_legacy))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024));

    let api = Router::new()
        .route("/auth/config", get(auth::auth_config))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/session", get(auth::session))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/oidc/login", get(oidc::start))
        .route("/auth/oidc/callback", get(oidc::callback))
        .route("/me", get(me::me))
        .route("/me/usage", get(me::my_usage))
        .route("/me/models", get(me::my_models))
        .route("/me/keys", get(me::my_keys).post(me::create_my_key))
        .route("/me/keys/{id}", axum::routing::delete(me::revoke_my_key))
        .route("/admin/analytics", get(analytics::overview))
        .route("/admin/requests", get(analytics::requests))
        .route("/admin/live", get(analytics::live))
        .route("/admin/users", get(admin::list_users).post(admin::create_user))
        .route("/admin/users/{id}", get(admin::get_user).patch(admin::patch_user).delete(admin::delete_user))
        .route("/admin/users/{id}/password", post(admin::reset_password))
        .route("/admin/users/{id}/groups", put(admin::set_user_groups))
        .route("/admin/users/{id}/quota", put(admin::put_user_quota).delete(admin::delete_user_quota))
        .route("/admin/groups", get(admin::list_groups).post(admin::create_group))
        .route("/admin/groups/{id}", patch(admin::patch_group).delete(admin::delete_group))
        .route("/admin/groups/{id}/members", get(admin::group_members).put(admin::set_group_members))
        .route("/admin/groups/{id}/quota", put(admin::put_group_quota).delete(admin::delete_group_quota))
        .route("/admin/quota/default", get(admin::get_default_quota).put(admin::put_default_quota))
        .route("/admin/connections", get(admin::list_upstreams).post(admin::create_upstream))
        .route("/admin/connections/probe", post(admin::probe_upstream))
        .route("/admin/connections/{id}", patch(admin::patch_upstream).delete(admin::delete_upstream))
        .route("/admin/connections/{id}/models", get(admin::discover_upstream))
        .route("/admin/models", get(admin::list_models).post(admin::create_model))
        .route("/admin/models/import", post(admin::import_models))
        .route("/admin/models/{id}", put(admin::update_model).delete(admin::delete_model))
        .route("/admin/models/{id}/enabled", put(admin::toggle_model))
        .route("/admin/keys", get(admin::list_keys).post(admin::create_key))
        .route("/admin/keys/{id}", axum::routing::delete(admin::revoke_key))
        .route("/admin/audit", get(admin::audit_log))
        .route("/admin/settings", get(admin::get_settings))
        .route("/admin/settings/general", put(admin::put_general))
        .route("/admin/settings/ldap", put(admin::put_ldap))
        .route("/admin/settings/ldap/test", post(admin::test_ldap))
        .route("/admin/settings/oidc", put(admin::put_oidc))
        .route("/admin/settings/oidc/test", post(admin::test_oidc))
        .fallback(|| async { error::ApiError::NotFound("no such API endpoint".into()) });

    let index = format!("{}/index.html", st.cfg.static_dir);
    let spa = ServeDir::new(&st.cfg.static_dir).fallback(ServeFile::new(index));

    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(gateway)
        .nest("/api", api)
        .fallback_service(spa)
        .with_state(st)
}

async fn healthcheck(bind: &str) -> i32 {
    let port = bind.rsplit(':').next().unwrap_or("8080");
    let url = format!("http://127.0.0.1:{port}/healthz");
    match reqwest::Client::new().get(url).timeout(Duration::from_secs(3)).send().await {
        Ok(r) if r.status().is_success() => 0,
        _ => 1,
    }
}

/// Ctrl+C, or SIGTERM from `docker stop`.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.ok();
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
    tracing::info!("shutting down");
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let bind_addr = env("AIP_BIND").unwrap_or_else(|| "0.0.0.0:8080".into());
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        std::process::exit(healthcheck(&bind_addr).await);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("AIP_LOG")
                .unwrap_or_else(|_| "ai_portal=info,tower_http=warn".into()),
        )
        .init();

    let secret = env("AIP_SECRET_KEY")
        .ok_or_else(|| anyhow::anyhow!("AIP_SECRET_KEY is required (openssl rand -hex 32)"))?;
    crypto::init(&secret);

    let cfg = Config {
        bind_addr,
        static_dir: env("AIP_STATIC_DIR").unwrap_or_else(|| "./static".into()),
        timezone: env("AIP_TIMEZONE").unwrap_or_else(|| "Asia/Jerusalem".into()),
        cookie_secure: env_bool("AIP_SECURE_COOKIES").unwrap_or(false),
    };

    let db_url = env("DATABASE_URL").ok_or_else(|| anyhow::anyhow!("DATABASE_URL is required"))?;
    let db = connect(&db_url).await?;
    sqlx::migrate!("./migrations").run(&db).await?;
    auth::bootstrap_admin(&db).await?;
    seed_from_env(&db).await?;
    tokio::spawn(retention_loop(db.clone()));

    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()?;

    let st = AppState {
        db,
        http,
        limits: Arc::new(limits::Limits::default()),
        cfg: Arc::new(cfg.clone()),
    };

    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr).await?;
    tracing::info!("AI portal listening on {}", cfg.bind_addr);
    axum::serve(listener, router(st))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

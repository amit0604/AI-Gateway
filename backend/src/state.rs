use std::sync::Arc;

use sqlx::PgPool;

use crate::limits::Limits;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind_addr: String,
    pub static_dir: String,
    pub timezone: String,
    pub cookie_secure: bool,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub http: reqwest::Client,
    pub limits: Arc<Limits>,
    pub cfg: Arc<Config>,
}

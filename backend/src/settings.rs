//! Runtime settings stored in the `settings` table, edited from the portal.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LdapSettings {
    pub enabled: bool,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub use_tls: bool,
    pub app_dn: String,
    /// Never sent to the browser; see `LdapSettingsView`.
    pub app_password: String,
    pub search_base: String,
    pub attr_username: String,
    pub attr_mail: String,
    pub attr_display_name: String,
    /// Extra LDAP filter ANDed into the user search, e.g. `(objectClass=user)`.
    pub search_filter: String,
    /// Members of this AD group (CN) become portal admins on login.
    pub admin_group: String,
    /// Only AD groups whose CN starts with this prefix are synced. Empty = all.
    pub group_prefix: String,
}

impl Default for LdapSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            label: "Active Directory".into(),
            host: String::new(),
            port: 389,
            use_tls: false,
            app_dn: String::new(),
            app_password: String::new(),
            search_base: String::new(),
            attr_username: "sAMAccountName".into(),
            attr_mail: "userPrincipalName".into(),
            attr_display_name: "displayName".into(),
            search_filter: String::new(),
            admin_group: String::new(),
            group_prefix: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OidcSettings {
    pub enabled: bool,
    pub label: String,
    /// Realm issuer, e.g. `https://keycloak.example.local/realms/myrealm`.
    pub issuer_url: String,
    pub client_id: String,
    /// Never sent to the browser.
    pub client_secret: String,
    pub scopes: String,
    pub username_claim: String,
    /// Users with this realm role, client role or group become portal admins.
    pub admin_role: String,
    /// Only groups (from the `groups` claim) starting with this prefix are synced. Empty = all.
    pub group_prefix: String,
    /// Skip TLS certificate checks towards Keycloak (internal CA not trusted yet).
    pub tls_insecure: bool,
}

impl Default for OidcSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            label: "Keycloak".into(),
            issuer_url: String::new(),
            client_id: "ai-portal".into(),
            client_secret: String::new(),
            scopes: "openid profile email".into(),
            username_claim: "preferred_username".into(),
            admin_role: String::new(),
            group_prefix: String::new(),
            tls_insecure: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    /// The address users open the portal at, e.g. `http://ai-portal:8080`.
    /// The OpenAI gateway is this plus `/v1`, the Ollama gateway this plus `/ollama`,
    /// and the SSO redirect URI this plus `/api/auth/oidc/callback`.
    pub portal_url: String,
    pub session_days: i64,
    /// Delete request log rows older than this many days. 0 = keep forever.
    pub retention_days: i64,
    /// Attribute requests made with a service key (Open WebUI) to the user in
    /// the X-OpenWebUI-User-Email header, creating the user if needed.
    pub webui_attribution: bool,
    /// How long a request waits for a free slot on a model with a concurrency limit.
    pub queue_timeout_secs: u64,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            portal_url: String::new(),
            session_days: 7,
            retention_days: 365,
            webui_attribution: true,
            queue_timeout_secs: 120,
        }
    }
}

/// Settings types name their secret fields so they are encrypted at rest.
pub trait Secrets {
    fn secrets(&mut self) -> Vec<&mut String> {
        vec![]
    }
}
impl Secrets for LdapSettings {
    fn secrets(&mut self) -> Vec<&mut String> {
        vec![&mut self.app_password]
    }
}
impl Secrets for OidcSettings {
    fn secrets(&mut self) -> Vec<&mut String> {
        vec![&mut self.client_secret]
    }
}
impl Secrets for GeneralSettings {}

pub async fn load<T: for<'de> Deserialize<'de> + Default + Secrets>(db: &PgPool, key: &str) -> T {
    let row: Option<(serde_json::Value,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = $1")
            .bind(key)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    let mut v: T = row
        .and_then(|(v,)| serde_json::from_value(v).ok())
        .unwrap_or_default();
    for s in v.secrets() {
        *s = crate::crypto::open(s);
    }
    v
}

pub async fn exists(db: &PgPool, key: &str) -> sqlx::Result<bool> {
    let r: Option<(String,)> = sqlx::query_as("SELECT key FROM settings WHERE key = $1")
        .bind(key)
        .fetch_optional(db)
        .await?;
    Ok(r.is_some())
}

pub async fn save<T: Serialize + Clone + Secrets>(db: &PgPool, key: &str, value: &T) -> sqlx::Result<()> {
    let mut sealed = value.clone();
    for s in sealed.secrets() {
        *s = crate::crypto::seal(s);
    }
    let v = serde_json::to_value(&sealed).expect("settings serialize");
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES ($1, $2, now())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
    )
    .bind(key)
    .bind(v)
    .execute(db)
    .await?;
    Ok(())
}

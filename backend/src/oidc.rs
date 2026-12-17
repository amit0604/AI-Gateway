//! Single sign-on with Keycloak (or any OpenID Connect provider), using the
//! authorization code flow with PKCE and a confidential client.
//!
//! The ID token is received directly from the token endpoint over the
//! back channel, so per OIDC Core 3.1.3.7 its signature check may be replaced
//! by the TLS connection to the provider; issuer, audience and nonce are checked.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::header::{LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::auth::{audit, cookie_value, create_session, load_user, sync_groups, upsert_directory_user};
use crate::settings::{self, GeneralSettings, OidcSettings};
use crate::state::AppState;
use crate::util::random_string;

const FLOW_COOKIE: &str = "aip_oidc";

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: Option<String>,
}

fn client(s: &OidcSettings) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .danger_accept_invalid_certs(s.tls_insecure)
        .build()
        .expect("http client")
}

async fn discover(s: &OidcSettings) -> anyhow::Result<Discovery> {
    let url = format!(
        "{}/.well-known/openid-configuration",
        s.issuer_url.trim_end_matches('/')
    );
    let d = client(s).get(url).send().await?.error_for_status()?.json().await?;
    Ok(d)
}

fn redirect_uri(g: &GeneralSettings) -> String {
    format!("{}/api/auth/oidc/callback", g.portal_url.trim_end_matches('/'))
}

fn redirect(to: &str, cookies: Vec<String>) -> Response {
    let mut r = (StatusCode::FOUND, [(LOCATION, to.to_string())]).into_response();
    for c in cookies {
        r.headers_mut().append(SET_COOKIE, c.parse().expect("cookie header"));
    }
    r
}

fn fail(msg: &str) -> Response {
    tracing::warn!("sso: {msg}");
    redirect(
        &format!("/?sso_error={}", urlenc(msg)),
        vec![format!("{FLOW_COOKIE}=; HttpOnly; SameSite=Lax; Path=/api/auth/oidc; Max-Age=0")],
    )
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub async fn start(State(st): State<AppState>) -> Response {
    let s: OidcSettings = settings::load(&st.db, "oidc").await;
    let g: GeneralSettings = settings::load(&st.db, "general").await;
    if !s.enabled {
        return fail("single sign-on is not enabled");
    }
    if g.portal_url.is_empty() {
        return fail("the portal address is not set; an admin must set it under Settings");
    }
    let d = match discover(&s).await {
        Ok(d) => d,
        Err(e) => return fail(&format!("cannot reach the SSO server: {e}")),
    };
    let state = random_string(32);
    let nonce = random_string(32);
    let verifier = random_string(64);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256",
        d.authorization_endpoint,
        urlenc(&s.client_id),
        urlenc(&redirect_uri(&g)),
        urlenc(&s.scopes),
        state,
        nonce,
        challenge
    );
    let cookie = format!(
        "{FLOW_COOKIE}={state}.{nonce}.{verifier}; HttpOnly; SameSite=Lax; Path=/api/auth/oidc; Max-Age=600"
    );
    redirect(&url, vec![cookie])
}

#[derive(Deserialize)]
pub struct CallbackQ {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

pub async fn callback(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<CallbackQ>) -> Response {
    if let Some(e) = q.error {
        return fail(&format!("{e}: {}", q.error_description.unwrap_or_default()));
    }
    let Some(flow) = cookie_value(&headers, FLOW_COOKIE) else {
        return fail("the sign-in took too long; try again");
    };
    let mut parts = flow.splitn(3, '.');
    let (Some(state), Some(nonce), Some(verifier)) = (parts.next(), parts.next(), parts.next()) else {
        return fail("bad sign-in state");
    };
    if q.state.as_deref() != Some(state) {
        return fail("sign-in state mismatch; try again");
    }
    let Some(code) = q.code else { return fail("no authorization code") };

    let s: OidcSettings = settings::load(&st.db, "oidc").await;
    let g: GeneralSettings = settings::load(&st.db, "general").await;
    let d = match discover(&s).await {
        Ok(d) => d,
        Err(e) => return fail(&format!("cannot reach the SSO server: {e}")),
    };
    let http = client(&s);
    let form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&client_secret={}&code_verifier={}",
        urlenc(&code),
        urlenc(&redirect_uri(&g)),
        urlenc(&s.client_id),
        urlenc(&s.client_secret),
        urlenc(verifier)
    );
    let tok: Value = match http
        .post(&d.token_endpoint)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => match r.json().await {
            Ok(v) => v,
            Err(e) => return fail(&format!("bad token response: {e}")),
        },
        Ok(r) => return fail(&format!("token exchange failed ({})", r.status())),
        Err(e) => return fail(&format!("token exchange failed: {e}")),
    };

    let Some(id_claims) = tok.get("id_token").and_then(Value::as_str).and_then(jwt_claims) else {
        return fail("no ID token; is 'openid' in the scopes?");
    };
    if id_claims.get("iss").and_then(Value::as_str) != Some(d.issuer.as_str()) {
        return fail("ID token issuer mismatch");
    }
    let aud_ok = match id_claims.get("aud") {
        Some(Value::String(a)) => *a == s.client_id,
        Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(&s.client_id)),
        _ => false,
    };
    if !aud_ok {
        return fail("ID token audience mismatch");
    }
    if id_claims.get("nonce").and_then(Value::as_str) != Some(nonce) {
        return fail("ID token nonce mismatch");
    }

    // Merge in userinfo (Keycloak puts mapped claims such as groups there).
    let mut claims = id_claims;
    if let (Some(ep), Some(at)) = (&d.userinfo_endpoint, tok.get("access_token").and_then(Value::as_str)) {
        if let Ok(r) = http.get(ep).bearer_auth(at).send().await {
            if let Ok(Value::Object(info)) = r.json::<Value>().await {
                if let Value::Object(c) = &mut claims {
                    for (k, v) in info {
                        c.insert(k, v);
                    }
                }
            }
        }
        // Realm and client roles live in the access token.
        if let Some(Value::Object(ac)) = jwt_claims(at) {
            if let Value::Object(c) = &mut claims {
                for k in ["realm_access", "resource_access"] {
                    if let Some(v) = ac.get(k) {
                        c.entry(k.to_string()).or_insert(v.clone());
                    }
                }
            }
        }
    }

    let Some(username) = claims
        .get(&s.username_claim)
        .and_then(Value::as_str)
        .map(|u| u.trim().to_lowercase())
        .filter(|u| !u.is_empty())
    else {
        return fail(&format!("the token has no '{}' claim", s.username_claim));
    };
    let name = claims.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let email = claims.get("email").and_then(Value::as_str).map(str::to_lowercase);
    let groups: Vec<String> = strings(claims.get("groups"))
        .into_iter()
        .map(|g| g.rsplit('/').next().unwrap_or(&g).to_string())
        .filter(|g| !g.is_empty())
        .collect();
    let mut roles = strings(claims.pointer("/realm_access/roles"));
    roles.extend(strings(claims.pointer(&format!("/resource_access/{}/roles", s.client_id))));
    let is_admin = !s.admin_role.is_empty()
        && roles.iter().chain(groups.iter()).any(|r| r.eq_ignore_ascii_case(&s.admin_role));

    let id = match upsert_directory_user(&st.db, "oidc", &username, &name, email.as_deref(), is_admin).await {
        Ok(id) => id,
        Err(e) => return fail(&e.message()),
    };
    let synced: Vec<String> = groups
        .into_iter()
        .filter(|g| s.group_prefix.is_empty() || g.starts_with(&s.group_prefix))
        .collect();
    if let Err(e) = sync_groups(&st.db, id, "oidc", &synced).await {
        return fail(&format!("group sync failed: {e}"));
    }
    let session = match create_session(&st, id).await {
        Ok(c) => c,
        Err(e) => return fail(&e.message()),
    };
    if let Ok(u) = load_user(&st.db, id).await {
        audit(&st, Some(&u), "login", &u.username, json!({ "method": "oidc" })).await;
    }
    redirect(
        "/",
        vec![
            session,
            format!("{FLOW_COOKIE}=; HttpOnly; SameSite=Lax; Path=/api/auth/oidc; Max-Age=0"),
        ],
    )
}

/// Admin check of the SSO settings: fetches the discovery document.
pub async fn test(s: &OidcSettings) -> anyhow::Result<Value> {
    let d = discover(s).await?;
    Ok(json!({ "issuer": d.issuer, "authorization_endpoint": d.authorization_endpoint }))
}

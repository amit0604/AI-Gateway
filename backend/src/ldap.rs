//! Active Directory login: bind with the application DN, find the user,
//! then bind as the user to check the password.

use std::time::Duration;

use ldap3::{ldap_escape, LdapConnAsync, LdapConnSettings, Scope, SearchEntry};

use crate::settings::LdapSettings;

pub struct LdapUser {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    /// CNs of the groups in memberOf.
    pub groups: Vec<String>,
}

pub enum LdapOutcome {
    Ok(LdapUser),
    BadCredentials,
}

fn url(s: &LdapSettings) -> String {
    let scheme = if s.use_tls { "ldaps" } else { "ldap" };
    format!("{scheme}://{}:{}", s.host, s.port)
}

async fn connect(s: &LdapSettings) -> anyhow::Result<ldap3::Ldap> {
    let settings = LdapConnSettings::new().set_conn_timeout(Duration::from_secs(8));
    let (conn, ldap) = LdapConnAsync::with_settings(settings, &url(s)).await?;
    ldap3::drive!(conn);
    Ok(ldap)
}

fn first(entry: &SearchEntry, attr: &str) -> Option<String> {
    entry
        .attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(attr))
        .and_then(|(_, v)| v.first().cloned())
        .filter(|v| !v.is_empty())
}

fn cn_of(dn: &str) -> Option<String> {
    let rdn = dn.split(',').next()?;
    let (k, v) = rdn.split_once('=')?;
    k.trim().eq_ignore_ascii_case("cn").then(|| v.trim().to_string())
}

pub async fn authenticate(s: &LdapSettings, username: &str, password: &str) -> anyhow::Result<LdapOutcome> {
    if password.is_empty() {
        // An empty password is an anonymous bind in LDAP and would "succeed".
        return Ok(LdapOutcome::BadCredentials);
    }
    let mut ldap = connect(s).await?;
    ldap.simple_bind(&s.app_dn, &s.app_password).await?.success()?;

    let user_filter = format!("({}={})", s.attr_username, ldap_escape(username));
    let filter = if s.search_filter.trim().is_empty() {
        user_filter
    } else {
        format!("(&{}{})", user_filter, s.search_filter.trim())
    };
    let attrs = vec![
        s.attr_username.as_str(),
        s.attr_mail.as_str(),
        s.attr_display_name.as_str(),
        "memberOf",
    ];
    let (entries, _) = ldap
        .search(&s.search_base, Scope::Subtree, &filter, attrs)
        .await?
        .success()?;
    let Some(entry) = entries.into_iter().next() else {
        ldap.unbind().await.ok();
        return Ok(LdapOutcome::BadCredentials);
    };
    let entry = SearchEntry::construct(entry);
    ldap.unbind().await.ok();

    // Check the password with a fresh connection bound as the user.
    let mut user_conn = connect(s).await?;
    let ok = user_conn
        .simple_bind(&entry.dn, password)
        .await?
        .success()
        .is_ok();
    user_conn.unbind().await.ok();
    if !ok {
        return Ok(LdapOutcome::BadCredentials);
    }

    let groups = entry
        .attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("memberOf"))
        .map(|(_, v)| v.iter().filter_map(|dn| cn_of(dn)).collect())
        .unwrap_or_default();

    Ok(LdapOutcome::Ok(LdapUser {
        username: first(&entry, &s.attr_username)
            .unwrap_or_else(|| username.to_string())
            .to_lowercase(),
        display_name: first(&entry, &s.attr_display_name).unwrap_or_default(),
        email: first(&entry, &s.attr_mail).map(|m| m.to_lowercase()),
        groups,
    }))
}

/// Binds with the application DN and counts the entries under the search base.
pub async fn test(s: &LdapSettings) -> anyhow::Result<usize> {
    let mut ldap = connect(s).await?;
    ldap.simple_bind(&s.app_dn, &s.app_password).await?.success()?;
    let filter = format!("({}=*)", s.attr_username);
    let (entries, _) = ldap
        .search(&s.search_base, Scope::Subtree, &filter, vec!["1.1"])
        .await?
        .success()?;
    ldap.unbind().await.ok();
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::cn_of;

    #[test]
    fn parses_cn() {
        assert_eq!(cn_of("CN=AI_Users,OU=Groups,DC=x").as_deref(), Some("AI_Users"));
        assert_eq!(cn_of("OU=Groups,DC=x"), None);
    }
}

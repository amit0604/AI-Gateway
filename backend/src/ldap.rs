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
    /// Sign-in refused; the reason is for the audit log, never for the client.
    Rejected(String),
}

/// The name without a `DOMAIN\\` prefix.
fn bare_name(input: &str) -> &str {
    input.rsplit('\\').next().unwrap_or(input).trim()
}

/// Accepts `user`, `DOMAIN\\user` and `user@domain`.
fn user_filter(attr: &str, input: &str) -> String {
    let name = bare_name(input);
    if name.contains('@') && !attr.eq_ignore_ascii_case("userPrincipalName") {
        format!("(|({attr}={0})(userPrincipalName={0}))", ldap_escape(name))
    } else {
        format!("({attr}={})", ldap_escape(name))
    }
}

/// The search filter for a sign-in. An extra filter that contains
/// `{username}` (Open WebUI style) is the whole filter, with the typed name
/// put in; any other extra filter is added to the username match.
fn build_filter(attr: &str, extra: &str, input: &str) -> String {
    let own = user_filter(attr, input);
    if extra.is_empty() {
        own
    } else if extra.contains("{username}") {
        let f = extra.replace("{username}", &ldap_escape(bare_name(input)));
        if f.starts_with('(') { f } else { format!("({f})") }
    } else {
        let extra = if extra.starts_with('(') { extra.to_string() } else { format!("({extra})") };
        format!("(&{own}{extra})")
    }
}

/// Turns Active Directory's bind error ("... data 52e, ...") into plain words.
fn bind_reason(text: &str) -> String {
    let code = text
        .split("data ")
        .nth(1)
        .map(|r| r.split(|c: char| c == ',' || c.is_whitespace()).next().unwrap_or(""))
        .unwrap_or("");
    let plain = match code {
        "52e" => "wrong password",
        "525" => "user not found",
        "530" => "not permitted to sign in at this time",
        "531" => "not permitted to sign in from this workstation",
        "532" => "password expired",
        "533" => "account disabled",
        "701" => "account expired",
        "773" => "user must change password at next logon",
        "775" => "account locked",
        _ => "",
    };
    if plain.is_empty() {
        format!("directory refused the password: {}", text.trim())
    } else {
        format!("{plain} (AD code {code})")
    }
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
        return Ok(LdapOutcome::Rejected("empty password".into()));
    }
    let mut ldap = connect(s).await?;
    ldap.simple_bind(&s.app_dn, &s.app_password).await?.success()?;

    let filter = build_filter(&s.attr_username, s.search_filter.trim(), username);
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
    ldap.unbind().await.ok();
    // AD can add referrals to the results; only real entries count.
    let mut found: Vec<SearchEntry> = entries
        .into_iter()
        .filter(|e| !e.is_ref() && !e.is_intermediate())
        .map(SearchEntry::construct)
        .collect();
    if found.len() > 1 {
        return Ok(LdapOutcome::Rejected(format!(
            "{} entries match {filter} under {}",
            found.len(),
            s.search_base
        )));
    }
    let Some(entry) = found.pop() else {
        return Ok(LdapOutcome::Rejected(format!(
            "no entry matches {filter} under {}",
            s.search_base
        )));
    };

    // Check the password with a fresh connection bound as the user.
    let mut user_conn = connect(s).await?;
    let bind = user_conn.simple_bind(&entry.dn, password).await?;
    user_conn.unbind().await.ok();
    if bind.rc != 0 {
        return Ok(LdapOutcome::Rejected(format!("{}: {}", entry.dn, bind_reason(&bind.text))));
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
    use super::{bind_reason, build_filter, cn_of, user_filter};

    #[test]
    fn username_placeholder() {
        assert_eq!(
            build_filter("sAMAccountName", "(|(sAMAccountName={username})(cn={username}))", "EXAMPLE\\jdoe"),
            "(|(sAMAccountName=jdoe)(cn=jdoe))"
        );
        assert_eq!(
            build_filter("sAMAccountName", "(objectClass=user)", "jdoe"),
            "(&(sAMAccountName=jdoe)(objectClass=user))"
        );
        assert_eq!(build_filter("sAMAccountName", "", "a*"), "(sAMAccountName=a\\2a)");
    }

    #[test]
    fn accepts_domain_forms() {
        assert_eq!(user_filter("sAMAccountName", "EXAMPLE\\jdoe"), "(sAMAccountName=jdoe)");
        assert_eq!(
            user_filter("sAMAccountName", "jdoe@example.local"),
            "(|(sAMAccountName=jdoe@example.local)(userPrincipalName=jdoe@example.local))"
        );
    }

    #[test]
    fn explains_ad_codes() {
        let t = "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 773, v4563";
        assert_eq!(bind_reason(t), "user must change password at next logon (AD code 773)");
    }

    #[test]
    fn parses_cn() {
        assert_eq!(cn_of("CN=AI_Users,OU=Groups,DC=x").as_deref(), Some("AI_Users"));
        assert_eq!(cn_of("OU=Groups,DC=x"), None);
    }
}

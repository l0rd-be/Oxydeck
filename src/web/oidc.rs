//! OpenID Connect SSO sign-in, whatever the provider: authorization code flow + PKCE, confidential client.
//!
//! The ID token comes straight from the token endpoint over HTTPS: the OIDC spec
//! (Core §3.1.3.7) then allows relying on TLS instead of the signature. We still check
//! the issuer, audience, expiry, nonce and group.
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, PrivateCookieJar, SameSite};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{AppState, auth, settings::active_oidc};
use crate::{
    config::OidcConfig,
    hub::now_ms,
    i18n::{msg, t, told},
    store::SsoUser,
};

const FLOW_COOKIE: &str = "oxydeck_oidc";
const FLOW_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Debug, Deserialize)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    /// Ways a client may give its secret to the token endpoint; only `client_secret_basic` when missing, says the spec.
    #[serde(default)]
    pub token_endpoint_auth_methods_supported: Vec<String>,
    /// Checked by the connection test, when the issuer publishes it.
    #[serde(default)]
    pub scopes_supported: Option<Vec<String>>,
    /// Offered as a list for the groups claim, when the issuer publishes it.
    #[serde(default)]
    pub claims_supported: Option<Vec<String>>,
}

/// The settings page waits for the lists: a provider that is slow to answer gets free text instead.
const LISTS_WAIT: Duration = Duration::from_secs(4);
/// A provider may move its endpoints without changing its address: its configuration is read again after a while.
const DISCOVERY_KEPT: Duration = Duration::from_secs(3600);

fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("random generator unavailable");
    B64.encode(b)
}

pub fn pkce_challenge(verifier: &str) -> String {
    B64.encode(Sha256::digest(verifier.as_bytes()))
}

/// Return address, to register with the provider.
pub fn redirect_uri(st: &AppState) -> String {
    format!("{}/auth/callback", st.cfg.public_url)
}

/// We rely on TLS rather than token signatures: HTTPS is required, except on the local machine.
fn require_tls(raw: &str) -> Result<()> {
    let url = reqwest::Url::parse(raw).with_context(|| msg!("invalid address: {0}", raw))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        bail!(msg!("{0} must start with https://", raw));
    }
    Ok(())
}

/// Always asks the issuer; the sign-ins that follow use this answer.
async fn fetch_discovery(st: &AppState, issuer: &str) -> Result<Discovery> {
    let d = fetch_discovery_within(st, issuer, None).await?;
    *st.oidc_discovery.lock().unwrap() = Some((issuer.to_string(), d.clone(), Instant::now() + DISCOVERY_KEPT));
    Ok(d)
}

/// Claims the issuer offers, for the settings form.
pub async fn offered(st: &AppState, issuer: &str) -> Result<Discovery> {
    fetch_discovery_within(st, issuer, Some(LISTS_WAIT)).await
}

async fn fetch_discovery_within(st: &AppState, issuer: &str, wait: Option<Duration>) -> Result<Discovery> {
    require_tls(issuer)?;
    let url = format!("{issuer}/.well-known/openid-configuration");
    let mut req = st.http.get(&url);
    if let Some(wait) = wait {
        req = req.timeout(wait);
    }
    let resp = req.send().await.and_then(|r| r.error_for_status());
    let d: Discovery = resp
        .map_err(|e| anyhow!(msg!("provider can't be reached ({0}): {1}", url, crate::clients::why(e))))?
        .json()
        .await
        .map_err(|_| anyhow!(msg!("{0} doesn't return an OpenID Connect configuration", url)))?;
    if d.issuer.trim_end_matches('/') != issuer {
        bail!(msg!("this issuer announces another address: {0}", d.issuer));
    }
    require_tls(&d.authorization_endpoint)?;
    require_tls(&d.token_endpoint)?;
    Ok(d)
}

/// Configuration published by the issuer, kept in memory for `DISCOVERY_KEPT`.
async fn discovery(st: &AppState, oidc: &OidcConfig) -> Result<Discovery> {
    let cached = st.oidc_discovery.lock().unwrap().clone();
    if let Some((issuer, d, until)) = cached
        && issuer == oidc.issuer
        && Instant::now() < until
    {
        return Ok(d);
    }
    fetch_discovery(st, &oidc.issuer).await
}

/// The `client_secret_basic` method encodes both values before joining them (RFC 6749 §2.3.1).
fn form_encoded(value: &str) -> String {
    let mut url = reqwest::Url::parse("http://localhost").expect("constant address");
    url.query_pairs_mut().append_key_only(value);
    url.query().unwrap_or_default().to_string()
}

async fn exchange(st: &AppState, d: &Discovery, oidc: &OidcConfig, code: &str, verifier: &str) -> Result<Value> {
    let redirect = redirect_uri(st);
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect.as_str()),
        ("code_verifier", verifier),
    ];
    let mut req = st.http.post(&d.token_endpoint);
    if d.token_endpoint_auth_methods_supported.iter().any(|m| m == "client_secret_post") {
        form.extend([("client_id", oidc.client_id.as_str()), ("client_secret", oidc.client_secret.as_str())]);
    } else {
        req = req.basic_auth(form_encoded(&oidc.client_id), Some(form_encoded(&oidc.client_secret)));
    }
    req.form(&form)
        .send()
        .await
        .map_err(|e| anyhow!(msg!("can't exchange the code: {0}", crate::clients::why(e))))?
        .json()
        .await
        .map_err(|_| anyhow!(msg!("token response can't be read")))
}

/// Tries a configuration before saving it: does the issuer answer, and does it accept this client?
/// We present a dummy code: a recognised client gets "invalid_grant" (then returns `true`).
pub async fn check(st: &AppState, oidc: &OidcConfig) -> Result<bool> {
    let d = fetch_discovery(st, &oidc.issuer).await?;
    let resp = exchange(st, &d, oidc, "configuration-test", &random_token()).await?;
    match resp["error"].as_str() {
        Some("invalid_grant") => Ok(true),
        Some(e @ ("invalid_client" | "unauthorized_client")) => {
            bail!(msg!(
                "the provider refuses this client ID or secret ({0})",
                resp["error_description"].as_str().unwrap_or(e)
            ))
        }
        _ => Ok(false),
    }
}

/// Requested scopes the issuer does not list; none when it publishes no list.
pub async fn unlisted_scopes(st: &AppState, oidc: &OidcConfig) -> Vec<String> {
    let Ok(Some(listed)) = fetch_discovery(st, &oidc.issuer).await.map(|d| d.scopes_supported) else {
        return Vec::new();
    };
    oidc.scopes().split(' ').filter(|s| !listed.iter().any(|l| l == s)).map(String::from).collect()
}

/// Person recognised by the provider.
#[derive(Debug)]
pub struct Identity {
    /// Hash of `iss` and `sub`: the only stable identifier, since the user can be renamed at the provider.
    pub id: String,
    pub login: String,
    pub name: String,
    /// Configured admin group, if the person is a member.
    pub admin_group: Option<String>,
}

/// General admin through their group. Changing or clearing the setting removes this right at once; leaving the group, at the next sign-in.
pub fn admin_by_group(st: &AppState, user: &SsoUser) -> bool {
    user.admin_group.as_ref().is_some_and(|g| !g.is_empty() && active_oidc(st).is_some_and(|o| o.admin_group == *g))
}

/// Verified claims of the ID token; returns the person.
pub fn check_id_token(id_token: &str, issuer: &str, cfg: &OidcConfig, nonce: &str, now_s: i64) -> Result<Identity> {
    let payload = id_token.split('.').nth(1).ok_or_else(|| anyhow!(msg!("malformed identity token")))?;
    let claims: Value = serde_json::from_slice(
        &B64.decode(payload.trim_end_matches('=')).context(msg!("badly encoded identity token"))?,
    )?;
    if claims["iss"].as_str() != Some(issuer) {
        bail!(msg!("unexpected token issuer"));
    }
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == &cfg.client_id,
        Value::Array(a) => a.iter().any(|v| v.as_str() == Some(cfg.client_id.as_str())),
        _ => false,
    };
    if !aud_ok {
        bail!(msg!("token meant for another application"));
    }
    if claims["exp"].as_i64().is_none_or(|exp| exp < now_s) {
        bail!(msg!("token expired"));
    }
    if claims["nonce"].as_str() != Some(nonce) {
        bail!(msg!("wrong token nonce"));
    }
    // A list, or plain text with some providers. Keycloak may prefix groups with "/".
    let groups = &claims[cfg.groups_claim()];
    let member_of = |wanted: &str| {
        let same = |g: &Value| g.as_str().is_some_and(|g| g.trim_start_matches('/') == wanted);
        groups.as_array().map_or_else(|| same(groups), |list| list.iter().any(same))
    };
    let sub = claims["sub"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!(msg!("token without an account identifier (“sub”)")))?;
    let user = claims["preferred_username"].as_str().unwrap_or(sub);
    if groups.is_null() {
        bail!(msg!(
            "the provider did not send the groups of {0} (“{1}” missing from the token): check the scopes and the claim in the settings",
            user,
            cfg.groups_claim()
        ));
    }
    if !member_of(&cfg.allowed_group) {
        bail!(msg!("{0} is not in the group “{1}”", user, cfg.allowed_group));
    }
    Ok(Identity {
        id: B64.encode(Sha256::digest(format!("{issuer}\0{sub}"))),
        login: user.to_string(),
        name: claims["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(user)
            .chars()
            .take(100)
            .collect(),
        admin_group: Some(&cfg.admin_group).filter(|g| !g.is_empty() && member_of(g)).cloned(),
    })
}

/// SSO failure: back to the sign-in page, where the local account remains usable.
fn fail(st: &AppState, status: StatusCode, msg: impl std::fmt::Display) -> Response {
    tracing::warn!("SSO sign-in refused: {msg}");
    (status, auth::login_screen(st, Some(t!("Sign-in refused: {0}", msg)))).into_response()
}

pub async fn login(State(st): State<AppState>, jar: PrivateCookieJar) -> Response {
    let Some(oidc) = active_oidc(&st) else { return StatusCode::NOT_FOUND.into_response() };
    let d = match discovery(&st, &oidc).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("SSO sign-in impossible: {e:#}");
            let msg = t!("{0} can't be reached: try again later or use a local account", oidc.name());
            return (StatusCode::BAD_GATEWAY, auth::login_screen(&st, Some(msg))).into_response();
        }
    };
    let (state, nonce, verifier) = (random_token(), random_token(), random_token());
    let mut url = reqwest::Url::parse(&d.authorization_endpoint).expect("invalid authorization URL");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &oidc.client_id)
        .append_pair("redirect_uri", &redirect_uri(&st))
        .append_pair("scope", &oidc.scopes())
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &pkce_challenge(&verifier))
        .append_pair("code_challenge_method", "S256");
    let flow = Cookie::build((FLOW_COOKIE, format!("{state}|{nonce}|{verifier}|{}", now_ms() + FLOW_MS)))
        .path("/auth")
        .http_only(true)
        .secure(st.cfg.secure_cookies())
        .same_site(SameSite::Lax)
        .build();
    (jar.add(flow), Redirect::to(url.as_str())).into_response()
}

#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

pub async fn callback(State(st): State<AppState>, jar: PrivateCookieJar, Query(cb): Query<Callback>) -> Response {
    let Some(oidc) = active_oidc(&st) else { return StatusCode::NOT_FOUND.into_response() };
    let flow = jar.get(FLOW_COOKIE).map(|c| c.value().to_string()).unwrap_or_default();
    let parts: Vec<&str> = flow.split('|').collect();
    let [state, nonce, verifier, exp] = parts.as_slice() else {
        return fail(&st, StatusCode::BAD_REQUEST, msg!("attempt missing or expired, start again"));
    };
    if exp.parse::<i64>().unwrap_or(0) < now_ms() || cb.state.as_deref() != Some(*state) {
        return fail(&st, StatusCode::BAD_REQUEST, msg!("attempt invalid or expired, start again"));
    }
    // After the `state` check: otherwise a booby-trapped link could display text of its choice.
    if let Some(err) = cb.error {
        return fail(&st, StatusCode::FORBIDDEN, cb.error_description.unwrap_or(err));
    }
    let Some(code) = cb.code else { return fail(&st, StatusCode::BAD_REQUEST, msg!("missing code")) };
    let result = async {
        let d = discovery(&st, &oidc).await?;
        let resp = exchange(&st, &d, &oidc, &code, verifier).await?;
        let id_token = resp["id_token"].as_str().ok_or_else(|| {
            anyhow!(msg!(
                "no identity token ({0})",
                resp["error_description"].as_str().or(resp["error"].as_str()).unwrap_or("?")
            ))
        })?;
        let who = check_id_token(id_token, &d.issuer, &oidc, nonce, now_ms() / 1000)?;
        let jar = auth::with_sso_session(jar.clone(), &st, &who)?;
        tracing::info!(user = %who.login, "SSO sign-in");
        anyhow::Ok(jar.remove(Cookie::build(FLOW_COOKIE).path("/auth").build()))
    }
    .await;
    match result {
        Ok(jar) => (jar, Redirect::to("/")).into_response(),
        Err(e) => fail(&st, StatusCode::FORBIDDEN, told(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> OidcConfig {
        OidcConfig {
            issuer: "https://sso/realms/master".into(),
            client_id: "oxydeck".into(),
            client_secret: "s".into(),
            allowed_group: "Oxydeck".into(),
            ..Default::default()
        }
    }

    pub fn token(claims: Value) -> String {
        format!("{}.{}.sig", B64.encode(br#"{"alg":"RS256"}"#), B64.encode(claims.to_string()))
    }

    fn good() -> Value {
        serde_json::json!({"iss": "https://sso/realms/master", "aud": ["oxydeck", "account"], "exp": 2000, "nonce": "n",
                           "sub": "42", "preferred_username": "bsmith", "groups": ["OtherAdmins", "Oxydeck"]})
    }

    #[test]
    fn basic_credentials_are_encoded_first() {
        assert_eq!(form_encoded("oxydeck"), "oxydeck");
        assert_eq!(form_encoded("a:b c&d=é+%"), "a%3Ab+c%26d%3D%C3%A9%2B%25");
    }

    #[test]
    fn pkce_matches_rfc7636_example() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn valid_token_gives_username() {
        let check = |c: Value| check_id_token(&token(c), "https://sso/realms/master", &cfg(), "n", 1000);
        let bob = check(good()).unwrap();
        assert_eq!((bob.login.as_str(), bob.name.as_str()), ("bsmith", "bsmith"));

        // Renamed at the provider: same account. Same name, other `sub`: other account.
        let mut renamed = good();
        (renamed["preferred_username"], renamed["name"]) = (serde_json::json!("bob"), serde_json::json!("Bob Smith"));
        let renamed = check(renamed).unwrap();
        assert_eq!((renamed.id.as_str(), renamed.name.as_str()), (bob.id.as_str(), "Bob Smith"));
        let mut other = good();
        other["sub"] = serde_json::json!("43");
        assert_ne!(check(other).unwrap().id, bob.id);
        let mut nobody = good();
        nobody["sub"] = Value::Null;
        assert!(check(nobody).unwrap_err().to_string().contains("sub"));
    }

    #[test]
    fn bad_tokens_are_refused() {
        let _fr = crate::i18n::french();
        let issuer = "https://sso/realms/master";
        for (field, value, why) in [
            ("iss", serde_json::json!("https://evil"), "émetteur"),
            ("aud", serde_json::json!("other"), "autre application"),
            ("exp", serde_json::json!(10), "expiré"),
            ("nonce", serde_json::json!("x"), "nonce"),
            ("groups", serde_json::json!(["OtherViewers"]), "groupe"),
        ] {
            let mut c = good();
            c[field] = value;
            let err = check_id_token(&token(c), issuer, &cfg(), "n", 1000).unwrap_err().to_string();
            assert!(err.contains(why), "{field}: {err}");
        }
    }

    #[test]
    fn full_group_path_is_accepted() {
        let mut c = good();
        c["groups"] = serde_json::json!(["/Oxydeck"]);
        assert!(check_id_token(&token(c), "https://sso/realms/master", &cfg(), "n", 1000).is_ok());
    }

    #[test]
    fn admin_group_is_optional_and_never_replaces_the_allowed_one() {
        let check = |admin: &str, groups: Value| {
            let mut c = good();
            c["groups"] = groups;
            check_id_token(
                &token(c),
                "https://sso/realms/master",
                &OidcConfig { admin_group: admin.into(), ..cfg() },
                "n",
                1000,
            )
            .map(|who| who.admin_group)
        };
        let both = serde_json::json!(["/Oxydeck", "/Admins"]);
        assert_eq!(check("Admins", both.clone()).unwrap().as_deref(), Some("Admins"));
        assert_eq!(check("", both).unwrap(), None);
        assert_eq!(check("Admins", serde_json::json!(["Oxydeck"])).unwrap(), None);
        // A group with an empty name is not an empty setting.
        assert_eq!(check("", serde_json::json!(["Oxydeck", ""])).unwrap(), None);
        assert!(check("Admins", serde_json::json!(["Admins"])).is_err(), "outside the allowed group");
    }

    #[test]
    fn groups_come_from_the_chosen_claim() {
        let _fr = crate::i18n::french();
        let check = |claims: &Value, cfg: &OidcConfig| {
            check_id_token(&token(claims.clone()), "https://sso/realms/master", cfg, "n", 1000)
        };
        let roles = OidcConfig { groups_claim: "roles".into(), ..cfg() };
        let missing = check(&good(), &roles).unwrap_err().to_string();
        assert!(missing.contains("« roles » absent"), "{missing}");
        for (value, ok) in [
            (serde_json::json!(["Oxydeck"]), true),
            (serde_json::json!("Oxydeck"), true),
            (serde_json::json!("Oxydeck2"), false),
            (serde_json::json!([]), false),
        ] {
            let mut c = good();
            c["roles"] = value.clone();
            c["groups"] = serde_json::json!([]);
            assert_eq!(check(&c, &roles).is_ok(), ok, "{value}");
        }
    }
}

//! Local sign-in (database accounts and the environment account), encrypted-cookie session, and `Origin` header check on POSTs.
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Form,
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, PrivateCookieJar, SameSite};
use serde::Deserialize;
use tokio::sync::Semaphore;

use super::{
    AppState,
    account::{self, Kind, Me, look},
    oidc::{self, Identity},
    render,
    settings::active_oidc,
    views::LoginPage,
};
use crate::{
    authz::Access,
    hub::now_ms,
    i18n::{msg, t},
    store::Account,
};

const COOKIE: &str = "oxydeck_session";
const SESSION_MS: i64 = 12 * 3600 * 1000;
/// Duration with "Remember me".
const REMEMBER_MS: i64 = 30 * 24 * 3600 * 1000;

/// Shortest password accepted for a new one.
pub const PASSWORD_MIN: usize = 10;
/// Longest one: the sign-in page is open to everyone, and each password waits in memory for its turn to be checked.
pub const PASSWORD_MAX: usize = 1024;

fn too_long(password: &str) -> bool {
    password.chars().count() > PASSWORD_MAX
}

/// Argon2 takes 19 MB and a core for each password: a flood of sign-ins gets no more than this at a time.
static HASHING: Semaphore = Semaphore::const_new(3);
/// A refused sign-in waits this long, off the queue above: guessing takes time, others do not wait for it.
const REFUSED_WAIT: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 1000 });

/// Runs a hash or a check off the async threads, a few at a time.
async fn hashing<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _turn = HASHING.acquire().await?;
    Ok(tokio::task::spawn_blocking(work).await?)
}

/// Checks a new password, then hashes it.
pub async fn hash_new(password: String) -> Result<String> {
    if password.chars().count() < PASSWORD_MIN {
        bail!(msg!("the password must have at least {0} characters", PASSWORD_MIN));
    }
    hashing(move || hash_password(&password)).await?
}

/// Checks a password against a hash; a wrong one costs a wait. One too long to be saved is wrong without being checked.
pub async fn check(password: String, hash: String) -> Result<bool> {
    let ok = if too_long(&password) {
        drop(password);
        false
    } else {
        hashing(move || verify_password(&password, &hash)).await?
    };
    if !ok {
        tokio::time::sleep(REFUSED_WAIT).await;
    }
    Ok(ok)
}

pub fn hash_password(password: &str) -> Result<String> {
    if too_long(password) {
        bail!(msg!("the password must have at most {0} characters", PASSWORD_MAX));
    }
    Ok(Argon2::default().hash_password(password.as_bytes()).map_err(|e| anyhow!("{e}"))?.to_string())
}

/// The environment gives a hash: a password put there by mistake could never be checked.
pub fn is_hash(hash: &str) -> bool {
    PasswordHash::new(hash).is_ok()
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Fingerprint of OpenID Connect sessions: this prefix, then the account's stable ID. A hash contains no ":".
const SSO: &str = "sso:";
/// What is kept of a refused username.
const USERNAME_SHOWN: usize = 64;

/// Fingerprint of the hash put in the cookie: it changes with the password, which closes the account's sessions.
fn fingerprint(hash: &str) -> &str {
    hash.get(hash.len().saturating_sub(16)..).unwrap_or("")
}

/// Account in the cookie (`expiry|fingerprint|login`, or `expiry|sso:id|issuer`), if the session is still valid. Its rights come from the database, never from the cookie.
/// A session ends as soon as the account is deleted, and a local session also when its password changes,
/// an OpenID Connect one when it is turned off or moves to another provider.
pub fn session(jar: &PrivateCookieJar, st: &AppState) -> Option<Me> {
    let value = jar.get(COOKIE)?.value().to_string();
    let mut parts = value.splitn(3, '|');
    let (exp, print, login) = (parts.next()?, parts.next()?, parts.next()?);
    if exp.parse::<i64>().ok()? <= now_ms() {
        return None;
    }
    if let Some(id) = print.strip_prefix(SSO) {
        if active_oidc(st).is_none_or(|o| o.issuer != login) {
            return None;
        }
        let user = st.store.find_sso_user(id).ok()??;
        let access = if oidc::admin_by_group(st, &user) { Access::admin() } else { user.access };
        return Some(Me::new(Kind::Sso, &user.username, &user.name, id).stored(Account::Sso(user.id), access));
    }
    if st.cfg.admin_user.as_deref() == Some(login)
        && st.cfg.admin_password_hash.as_deref().map(fingerprint) == Some(print)
    {
        return Some(Me::new(Kind::Environment, login, login, login));
    }
    let (user, hash) = st.store.find_user(login).ok()??;
    let login = &user.username;
    (fingerprint(&hash) == print)
        .then(|| Me::new(Kind::Database, login, login, login).stored(Account::Local(user.id), user.access))
}

/// Origin as browsers send it: lower case, without the default port.
fn origin_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().map(|u| u.origin().ascii_serialization())
}

/// Any request that changes something must come from our own origin.
pub async fn check_origin(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let ok = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|o| origin_of(&st.cfg.public_url).as_deref() == Some(o));
    if ok {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, t!("Request origin refused (check {0})", "OXYDECK_PUBLIC_URL")).into_response()
    }
}

pub async fn require_login(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path == "/setup" || path == super::HEALTH || path.starts_with("/auth/") || path.starts_with("/assets/") {
        return next.run(req).await;
    }
    let target = if super::setup::needed(&st) {
        "/setup"
    } else if path == "/login" || account::me().is_some() {
        return next.run(req).await;
    } else {
        "/login"
    };
    if req.headers().contains_key("hx-request") {
        // Otherwise htmx follows the redirect and injects the login page into a fragment.
        return ([("hx-redirect", target)], StatusCode::UNAUTHORIZED).into_response();
    }
    Redirect::to(target).into_response()
}

pub async fn login_page(State(st): State<AppState>) -> Response {
    login_screen(&st, None)
}

/// Sign-in page, with the SSO error if any.
pub fn login_screen(st: &AppState, sso_error: Option<String>) -> Response {
    render(LoginPage {
        error: None,
        username: String::new(),
        remember: true,
        sso: active_oidc(st).map(|o| o.name().to_string()),
        look: look(),
        sso_error,
    })
}

#[derive(Deserialize)]
pub struct LoginForm {
    username: String,
    password: String,
    remember: Option<String>,
}

/// Checks the credentials; returns the exact name and the password hash.
async fn authenticate(st: &AppState, username: &str, password: String) -> Result<Option<(String, String)>> {
    let env = st.cfg.admin_user.clone().zip(st.cfg.admin_password_hash.clone()).filter(|(u, _)| u == username);
    let saved = st.store.find_user(username)?.map(|(user, hash)| (user.username, hash));
    let known: Vec<_> = env.into_iter().chain(saved).collect();
    if known.is_empty() {
        // Same duration as an existing account, so as not to reveal which usernames exist.
        static DUMMY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| hash_password("-").unwrap_or_default());
        check(password, DUMMY.clone()).await?;
        return Ok(None);
    }
    for (user, hash) in known {
        if check(password.clone(), hash.clone()).await? {
            return Ok(Some((user, hash)));
        }
    }
    Ok(None)
}

pub async fn login(State(st): State<AppState>, jar: PrivateCookieJar, Form(f): Form<LoginForm>) -> Response {
    let LoginForm { username, password, remember } = f;
    let remember = remember.is_some();
    let ttl = if remember { REMEMBER_MS } else { SESSION_MS };
    let signed = authenticate(&st, &username, password).await;
    // Neither the log nor the page has to carry a name longer than that of any account.
    let username: String = username.chars().take(USERNAME_SHOWN).collect();
    let error = match signed {
        Ok(Some((user, hash))) => {
            return (add_session(jar, &st, &user, fingerprint(&hash), ttl), Redirect::to("/")).into_response();
        }
        Ok(None) => {
            // Quoted: what was typed cannot pass for a line of the log.
            tracing::warn!(user = ?username, "sign-in failed");
            t!("Wrong username or password")
        }
        Err(e) => {
            tracing::error!("local sign-in: {e:#}");
            t!("Can't sign in: internal error")
        }
    };
    render(LoginPage {
        error: Some(error),
        username,
        remember,
        sso: active_oidc(&st).map(|o| o.name().to_string()),
        look: look(),
        sso_error: None,
    })
}

/// Saves the account, or updates its name and group, then opens its session.
pub fn with_sso_session(jar: PrivateCookieJar, st: &AppState, who: &Identity) -> Result<PrivateCookieJar> {
    st.store.save_sso_login(&who.id, &who.login, &who.name, who.admin_group.as_deref())?;
    let issuer = active_oidc(st).map(|o| o.issuer).unwrap_or_default();
    Ok(add_session(jar, st, &issuer, &format!("{SSO}{}", who.id), SESSION_MS))
}

/// Opens a session for a database account, tied to its current password.
pub fn with_local_session(jar: PrivateCookieJar, st: &AppState, user: &str, hash: &str) -> PrivateCookieJar {
    add_session(jar, st, user, fingerprint(hash), SESSION_MS)
}

fn add_session(jar: PrivateCookieJar, st: &AppState, user: &str, print: &str, ttl_ms: i64) -> PrivateCookieJar {
    let cookie = Cookie::build((COOKIE, format!("{}|{print}|{user}", now_ms() + ttl_ms)))
        .path("/")
        .http_only(true)
        .secure(st.cfg.secure_cookies())
        .same_site(SameSite::Lax)
        .max_age(cookie::time::Duration::milliseconds(ttl_ms))
        .build();
    jar.add(cookie)
}

pub async fn logout(jar: PrivateCookieJar) -> Response {
    (jar.remove(Cookie::build(COOKIE).path("/").build()), Redirect::to("/login")).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip() {
        let h = hash_password("hunter42").unwrap();
        assert!(verify_password("hunter42", &h));
        assert!(!verify_password("nope", &h));
        assert!(!verify_password("hunter42", "not-a-hash"));
    }

    #[tokio::test]
    async fn only_a_few_passwords_are_hashed_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let work = || {
            MOST.fetch_max(NOW.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(5));
            NOW.fetch_sub(1, Ordering::SeqCst);
        };
        let all: Vec<_> = (0..20).map(|_| tokio::spawn(hashing(work))).collect();
        for one in all {
            one.await.unwrap().unwrap();
        }
        assert!((1..=3).contains(&MOST.load(Ordering::SeqCst)));
    }

    #[test]
    fn origin_parsing() {
        for (url, origin) in [
            ("https://dl.example.org", "https://dl.example.org"),
            ("https://DL.example.org:443/", "https://dl.example.org"),
            ("http://localhost:8080/sub", "http://localhost:8080"),
        ] {
            assert_eq!(origin_of(url).as_deref(), Some(origin), "{url}");
        }
        assert_eq!(origin_of("dl.example.org"), None);
    }
}

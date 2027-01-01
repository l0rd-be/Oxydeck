//! The web interface: its routes, the state they share, the static files and the security headers.
mod access;
pub mod account;
pub mod auth;
mod downloads;
pub mod oidc;
mod pages;
mod search;
pub mod settings;
pub mod setup;
mod users;
pub mod views;

/// Version of the static files (start-up time): appended to URLs to bypass caches.
pub fn asset_v() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| crate::hub::now_ms().to_string())
}

/// Icon of the sprite, decorative: the text beside it or the label of its button says what it is.
pub struct Icon<N, C>(N, C);

impl<N, C> askama::filters::HtmlSafe for Icon<N, C>
where
    N: std::fmt::Display,
    C: std::fmt::Display,
{
}

impl<N: std::fmt::Display, C: std::fmt::Display> std::fmt::Display for Icon<N, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let (Icon(name, class), v) = (self, asset_v());
        write!(f, r#"<svg class="i{class}" aria-hidden="true"><use href="/assets/icons.svg?v={v}#{name}"/></svg>"#)
    }
}

pub fn icon<N: std::fmt::Display>(name: N) -> Icon<N, &'static str> {
    Icon(name, "")
}

/// Same, with a class of its own.
pub fn icon_as<N: std::fmt::Display>(name: N, class: impl std::fmt::Display) -> Icon<N, String> {
    Icon(name, format!(" {class}"))
}

use askama::Template;
use axum::{
    Router,
    extract::{DefaultBodyLimit, FromRef, Path, RawQuery, Request},
    http::{HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::Key;
use rust_embed::Embed;
use std::sync::Arc;
use tower_http::compression::{CompressionLayer, DefaultPredicate, Predicate, predicate::NotForContentType};

use crate::{config::Config, hub::Hub, indexers::Searches, releases::Releases, store::Store};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub store: Arc<Store>,
    pub hub: Hub,
    pub key: Key,
    pub http: reqwest::Client,
    pub releases: Releases,
    pub searches: Searches,
    /// Oxydeck's repository URL, empty if there is none.
    pub repository: String,
    /// Issuer, its published configuration and until when it is used.
    pub oidc_discovery: Arc<std::sync::Mutex<Option<(String, oidc::Discovery, std::time::Instant)>>>,
}

impl FromRef<AppState> for Key {
    fn from_ref(st: &AppState) -> Key {
        st.key.clone()
    }
}

impl AppState {
    pub fn new(cfg: Config, store: Store, hub: Hub) -> Self {
        let key = Key::derive_from(&cfg.secret_key);
        let http = hub.http();
        AppState {
            cfg: Arc::new(cfg),
            store: Arc::new(store),
            hub,
            key,
            releases: Releases::new(http.clone()),
            searches: Searches::default(),
            repository: crate::REPOSITORY.into(),
            http,
            oidc_discovery: Default::default(),
        }
    }
}

pub fn render<T: Template>(t: T) -> Response {
    match t.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!("template rendering: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, crate::i18n::t!("rendering error")).into_response()
        }
    }
}

#[derive(Embed)]
#[folder = "assets/"]
struct Assets;

/// What the browser keeps of a static file. A font changes name with its content, and the pages give the other
/// files an address that changes at each start (`asset_v`): at those addresses the content never changes.
/// A debug build reads the files again at each request (`reread`): nothing of it is kept, but the fonts.
fn cache_policy(path: &str, versioned: bool, reread: bool) -> &'static str {
    if path.ends_with(".woff2") || (versioned && !reread) { "public, max-age=31536000, immutable" } else { "no-cache" }
}

async fn asset(Path(path): Path<String>, RawQuery(query): RawQuery) -> Response {
    match Assets::get(&path) {
        Some(file) => {
            // The browser only reads its fetch-ahead rules under their own type.
            let mime = if path == "prefetch.json" {
                "application/speculationrules+json".parse().unwrap()
            } else {
                mime_guess::from_path(&path).first_or_octet_stream()
            };
            let versioned = query.is_some_and(|q| q.strip_prefix("v=") == Some(asset_v()));
            let cache = cache_policy(&path, versioned, cfg!(debug_assertions));
            ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, cache.into())], file.data)
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Only Oxydeck's own scripts run, with none in the pages, and no other site can frame them.
/// Styles are allowed in the pages: the main colour and the progress bars are set by their `style` attributes.
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; \
                   form-action 'self'; frame-ancestors 'none'";

/// Added to every answer. HSTS is left to the reverse proxy, which holds the certificate.
async fn security_headers(req: Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "same-origin"),
        // On a pointer resting on an entry of the menu, Chromium fetches its page before the click.
        (HeaderName::from_static("speculation-rules"), "\"/assets/prefetch.json\""),
    ] {
        resp.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    // Pages and figures belong to an account: nothing keeps them, so "Back" shows none after sign-out.
    // Static files say themselves how long they last.
    resp.headers_mut().entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    resp
}

/// Health probe for Docker and Kubernetes: no sign-in, no setup redirect.
pub const HEALTH: &str = "/healthz";

pub fn router(st: AppState) -> Router {
    // A little more than the file itself, for the other fields. Every other route keeps axum's 2 MB.
    let file_limit = DefaultBodyLimit::max(crate::clients::files::MAX_BYTES + (64 << 10));
    Router::new()
        .route("/", get(pages::dashboard))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/healthz", get(pages::healthz))
        .route("/logout", post(auth::logout))
        .route("/auth/login", get(oidc::login))
        .route("/auth/callback", get(oidc::callback))
        .route("/fragments/stats/{id}", get(pages::stats_fragment))
        .route("/instances", get(pages::instances).post(pages::create_instance))
        .route("/instances/test", post(pages::test_instance))
        .route("/instances/{id}", get(pages::instance_page).post(pages::update_instance))
        .route("/instances/{id}/edit", get(pages::edit_instance))
        .route("/instances/{id}/delete", post(pages::delete_instance))
        .route("/instances/{id}/pause", post(pages::pause))
        .route("/instances/{id}/resume", post(pages::resume))
        .route("/instances/{id}/limit", post(pages::limit))
        .route("/instances/{id}/limits/alternative", post(pages::alt_limits))
        .route("/instances/{id}/limits/alternative/values", get(pages::alt_values).post(pages::set_alt_values))
        .route("/instances/{id}/queue", post(pages::queue_action))
        .route("/instances/{id}/history", get(pages::history).post(pages::history_per_page))
        .route("/instances/{id}/downloads/delete", post(downloads::delete))
        .route("/instances/{id}/torrents/recheck", post(downloads::recheck))
        .route("/instances/{id}/torrents/trackers", get(downloads::trackers).post(downloads::contact_trackers))
        .route("/instances/{id}/warnings", get(pages::warnings).post(pages::clear_warnings))
        .route("/instances/{id}/queue/ids", get(downloads::queue_ids))
        .route("/instances/{id}/history/clear", post(downloads::clear_history))
        .route("/instances/{id}/queue/clear", post(downloads::clear_queue))
        .route("/instances/{id}/retry", post(downloads::retry))
        .route("/instances/{id}/category", get(downloads::category_dialog).post(downloads::set_category))
        .route("/instances/{id}/categories", get(downloads::categories))
        .route("/instances/{id}/add", post(downloads::add))
        .route("/instances/{id}/add-file", post(downloads::add_file).layer(file_limit))
        .route("/instances/{id}/send", post(downloads::send_found))
        .route("/search", get(search::page).post(search::search))
        .route("/search/results", get(search::results))
        .route("/search/send", get(search::send_dialog))
        .route("/notifications", get(pages::ends))
        .route("/setup", get(setup::account_page).post(setup::create_account))
        .route("/setup/instance", get(setup::instance_page).post(setup::create_instance))
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}/password", post(users::set_password))
        .route("/users/{id}/access", post(users::set_access))
        .route("/users/{id}/delete", post(users::delete))
        .route("/users/sso/{id}/access", post(users::set_sso_access))
        .route("/users/sso/{id}/delete", post(users::delete_sso))
        .route("/settings", get(settings::show))
        .route("/settings/refresh", post(settings::save_refresh))
        .route("/settings/updates", post(settings::save_updates))
        .route("/settings/reannounce", post(settings::save_reannounce))
        .route("/settings/disk", post(settings::save_disk))
        .route("/settings/webhook", post(settings::save_webhook))
        .route("/settings/webhook/test", post(settings::test_webhook))
        .route("/settings/indexers", post(settings::add_source))
        .route("/settings/indexers/test", post(settings::test_source))
        .route("/settings/indexers/{source}", get(settings::edit_source).post(settings::update_source))
        .route("/settings/indexers/{source}/delete", post(settings::remove_source))
        .route("/settings/oidc", post(settings::save_oidc))
        .route("/settings/oidc/test", post(settings::test_oidc))
        .route("/settings/oidc/lists", post(settings::oidc_lists))
        .route("/settings/oidc/reset", post(settings::reset_oidc))
        .route("/account", get(account::show))
        .route("/account/units", post(account::save_units))
        .route("/account/lang", post(account::save_lang))
        .route("/account/name", post(account::save_name))
        .route("/account/password", post(account::save_password))
        .route("/account/look", post(account::save_look))
        .route("/account/update", post(account::hide_update))
        .route("/api/instances/{id}/metrics", get(pages::metrics))
        .route("/assets/{*path}", get(asset))
        .layer(middleware::from_fn_with_state(st.clone(), auth::require_login))
        .layer(middleware::from_fn_with_state(st.clone(), auth::check_origin))
        // Last, hence around the others: they thus know the account, and their refusals are translated.
        .layer(middleware::from_fn_with_state(st.clone(), account::identify))
        .layer(middleware::from_fn(security_headers))
        // Pages and scripts travel at a quarter of their size; fonts are compressed already.
        .layer(CompressionLayer::new().compress_when(DefaultPredicate::new().and(NotForContentType::new("font/woff2"))))
        .with_state(st)
}

#[cfg(test)]
mod tests;

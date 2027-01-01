//! "Settings" page, reserved to general admins: refresh, updates, disk thresholds and OpenID Connect sign-in. These choices apply to every account.
//!
//! OpenID Connect priority: what is saved here, otherwise the `OXYDECK_OIDC_*` variables.
use std::time::Duration;

use anyhow::{Result, bail};
use axum::{
    Form,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::Form as ListForm;
use serde::{Deserialize, Serialize};

use super::{
    AppState,
    access::ManagesSettings,
    oidc,
    pages::{nav, server_error},
    render,
    views::{OidcFields, OidcLists, SettingsPage, SourceFields, TestResult},
};
use crate::{
    config::{OidcConfig, clean_group},
    i18n::{lang, msg, t, tn, told},
    indexers::{Access, App, Source},
    options::{self, Thresholds},
    store::normalize_url,
    webhook::Webhook,
};

const OIDC: &str = "oidc";

#[derive(Serialize, Deserialize)]
struct SavedOidc {
    enabled: bool,
    #[serde(flatten)]
    cfg: OidcConfig,
}

fn saved_oidc(st: &AppState) -> Result<Option<SavedOidc>> {
    Ok(match st.store.setting(OIDC)? {
        Some(json) => Some(serde_json::from_str(&json)?),
        None => None,
    })
}

/// OpenID Connect configuration in effect. If unreadable, SSO is cut and local sign-in carries on.
pub fn active_oidc(st: &AppState) -> Option<OidcConfig> {
    match saved_oidc(st) {
        Ok(Some(s)) => s.enabled.then_some(s.cfg),
        Ok(None) => st.cfg.oidc.clone(),
        Err(e) => {
            tracing::error!("OpenID Connect settings unreadable: {e:#}");
            None
        }
    }
}

#[derive(Deserialize)]
pub struct OidcForm {
    enabled: Option<String>,
    #[serde(default)]
    issuer: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    allowed_group: String,
    #[serde(default)]
    admin_group: String,
    #[serde(default)]
    name: String,
    /// Typed on the keyboard, separated by spaces.
    #[serde(default)]
    scopes: String,
    /// Chosen claim; empty when "Other…" is chosen, then `groups_claim_other` counts.
    #[serde(default)]
    groups_claim: String,
    #[serde(default)]
    groups_claim_other: String,
}

impl OidcForm {
    /// Scopes to save, `openid` first even if not typed, as it is mandatory;
    /// empty when they are the default ones, so the advanced options stay folded.
    fn scopes(&self) -> String {
        let mut list: Vec<&str> = vec!["openid"];
        for s in self.scopes.split([' ', ',']) {
            if !s.is_empty() && !list.contains(&s) {
                list.push(s);
            }
        }
        let default: Vec<&str> = OidcConfig::SCOPES.split(' ').collect();
        let same =
            default.iter().all(|d| *d == "openid" || list.contains(d)) && list.iter().all(|s| default.contains(s));
        if same { String::new() } else { list.join(" ") }
    }

    fn groups_claim(&self) -> String {
        let picked = Some(self.groups_claim.trim()).filter(|c| !c.is_empty()).unwrap_or(self.groups_claim_other.trim());
        if picked == OidcConfig::GROUPS_CLAIM { String::new() } else { picked.to_string() }
    }

    fn fields(&self) -> OidcFields {
        OidcFields {
            enabled: self.enabled.is_some(),
            issuer: self.issuer.clone(),
            client_id: self.client_id.clone(),
            allowed_group: self.allowed_group.clone(),
            admin_group: self.admin_group.clone(),
            name: self.name.clone(),
            scopes: self.scopes(),
            groups_claim: self.groups_claim(),
        }
    }

    /// Fills a blank secret with the known one, unless the issuer changes:
    /// otherwise typing another address would be enough to get the secret sent to it.
    fn into_config(self, known: Option<OidcConfig>) -> Result<OidcConfig> {
        let (scopes, groups_claim) = (self.scopes(), self.groups_claim());
        let issuer = normalize_url(&self.issuer)?;
        let typed = self.client_secret.trim();
        let client_secret = match known.filter(|k| !k.client_secret.is_empty()) {
            _ if !typed.is_empty() => typed.to_string(),
            Some(k) if k.issuer == issuer => k.client_secret,
            Some(_) => bail!(msg!("the issuer address has changed: enter the secret again")),
            None => bail!(msg!("the secret is required")),
        };
        let cfg = OidcConfig {
            issuer,
            client_id: self.client_id.trim().to_string(),
            client_secret,
            allowed_group: clean_group(&self.allowed_group),
            admin_group: clean_group(&self.admin_group),
            name: self.name.trim().to_string(),
            scopes,
            groups_claim,
        };
        if cfg.client_id.is_empty() || cfg.allowed_group.is_empty() {
            bail!(msg!("the client ID and the allowed group are required"));
        }
        Ok(cfg)
    }
}

/// Last known configuration, even disabled: it fills the form and supplies the blank secret.
fn known_oidc(st: &AppState) -> Result<Option<SavedOidc>> {
    Ok(saved_oidc(st)?.or_else(|| st.cfg.oidc.clone().map(|cfg| SavedOidc { enabled: true, cfg })))
}

/// What the page must show in addition to the settings in effect.
#[derive(Default)]
struct Shown {
    oidc: Option<OidcFields>,
    oidc_error: Option<String>,
    disk: Option<(String, String)>,
    disk_error: Option<String>,
    hook: Option<Webhook>,
    hook_error: Option<String>,
    /// Prowlarr or Jackett: the address typed, and why it was refused.
    source: Option<(App, String, String)>,
    /// Block to unfold.
    open: String,
    saved: String,
}

fn page(st: &AppState, shown: Shown) -> Response {
    let (known, read_error) = match known_oidc(st) {
        Ok(k) => (k, None),
        Err(e) => (None, Some(t!("OpenID Connect settings can't be read, enter them again: {0}", told(&e)))),
    };
    let has_secret = known.as_ref().is_some_and(|k| !k.cfg.client_secret.is_empty());
    let form = shown.oidc.unwrap_or_else(|| match known {
        Some(k) => OidcFields {
            enabled: k.enabled,
            issuer: k.cfg.issuer,
            client_id: k.cfg.client_id,
            allowed_group: k.cfg.allowed_group,
            admin_group: k.cfg.admin_group,
            name: k.cfg.name,
            scopes: k.cfg.scopes,
            groups_claim: k.cfg.groups_claim,
        },
        None => OidcFields::default(),
    });
    let status = if shown.oidc_error.is_some()
        || shown.disk_error.is_some()
        || shown.hook_error.is_some()
        || shown.source.is_some()
    {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    let (known_hook, hook_error) = match Webhook::saved(&st.store) {
        Ok(h) => (h, shown.hook_error),
        Err(e) => {
            let unreadable = t!("The webhook settings can't be read, enter them again: {0}", told(&e));
            (None, shown.hook_error.or(Some(unreadable)))
        }
    };
    let has_headers = known_hook.as_ref().is_some_and(|h| !h.headers.is_empty());
    let mut hook = shown.hook.or(known_hook).unwrap_or_else(Webhook::offered);
    // What was typed too: it may be a token, and the page would show it.
    hook.headers.clear();
    let mut typed = shown.source;
    let sources = App::ALL.map(|app| {
        let (known, unreadable) = match Access::saved(&st.store, app) {
            Ok(known) => (known, None),
            Err(e) => {
                let why = t!("The settings of {0} can't be read, enter them again: {1}", app.name(), told(&e));
                (None, Some(why))
            }
        };
        let has_key = known.is_some();
        let (url, error) = match typed.take_if(|t| t.0 == app) {
            Some((_, url, error)) => (url, Some(error)),
            None => (known.map(|k| k.url).unwrap_or_default(), unreadable),
        };
        SourceFields { app, url, has_key, error }
    });
    // The page doesn't wait for the issuer: its lists come afterwards.
    let offered_lists = lists(&form.groups_claim, None);
    let view = SettingsPage {
        nav: nav(st, "settings"),
        refresh: options::refresh_choices(st.cfg.poll),
        disk: shown.disk.unwrap_or_else(|| {
            let t = options::current().disk;
            (t.warning.to_string(), t.critical.to_string())
        }),
        disk_error: shown.disk_error,
        hook,
        has_headers,
        hook_error,
        open_sources: shown.open == "indexers"
            || sources.iter().any(|s| s.error.is_some() || s.app.code() == shown.saved),
        sources: sources.into(),
        form,
        has_secret,
        lists: offered_lists,
        redirect_uri: oidc::redirect_uri(st),
        in_env: st.cfg.oidc.is_some(),
        in_db: read_error.is_some() || matches!(st.store.setting(OIDC), Ok(Some(_))),
        saved: shown.saved,
        error: shown.oidc_error.or(read_error),
    };
    (status, render(view)).into_response()
}

#[derive(Deserialize)]
pub struct Saved {
    #[serde(default)]
    saved: String,
    #[serde(default)]
    open: String,
}

pub async fn show(_: ManagesSettings, State(st): State<AppState>, Query(q): Query<Saved>) -> Response {
    page(&st, Shown { saved: q.saved, open: q.open, ..Shown::default() })
}

#[derive(Deserialize)]
pub struct RefreshForm {
    refresh: String,
}

/// Applies to readings at once, to open pages at their next load.
pub async fn save_refresh(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<RefreshForm>) -> Response {
    let Some(secs) = f.refresh.parse().ok().filter(|s| options::refresh_choices(st.cfg.poll).contains(s)) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, t!("unknown refresh interval")).into_response();
    };
    match options::save_refresh(&st.store, secs) {
        Ok(()) => {
            st.hub.set_poll(Duration::from_secs(secs));
            Redirect::to("/settings").into_response()
        }
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub struct UpdatesForm {
    updates: Option<String>,
}

pub async fn save_updates(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<UpdatesForm>) -> Response {
    match options::save_updates(&st.store, f.updates.is_some()) {
        Ok(()) => Redirect::to("/settings").into_response(),
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub struct ReannounceForm {
    reannounce: Option<String>,
}

pub async fn save_reannounce(
    _: ManagesSettings,
    State(st): State<AppState>,
    Form(f): Form<ReannounceForm>,
) -> Response {
    let on = f.reannounce.is_some();
    match options::save_reannounce(&st.store, on) {
        Ok(()) => {
            st.hub.set_reannounce(on);
            Redirect::to("/settings").into_response()
        }
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub struct DiskForm {
    warning: String,
    critical: String,
}

pub async fn save_disk(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<DiskForm>) -> Response {
    match Thresholds::parse(&f.warning, &f.critical).and_then(|t| options::save_disk(&st.store, t)) {
        Ok(()) => Redirect::to("/settings?saved=disk#disk").into_response(),
        Err(e) => {
            page(&st, Shown { disk: Some((f.warning, f.critical)), disk_error: Some(told(&e)), ..Shown::default() })
        }
    }
}

#[derive(Deserialize)]
pub struct WebhookForm {
    enabled: Option<String>,
    #[serde(default)]
    url: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    headers: String,
    forget_headers: Option<String>,
    #[serde(default)]
    body: String,
    completed: Option<String>,
    failed: Option<String>,
    offline: Option<String>,
    disk: Option<String>,
}

impl WebhookForm {
    /// What was typed, and whether to forget the saved headers.
    fn typed(self) -> (Webhook, bool) {
        let hook = Webhook {
            enabled: self.enabled.is_some(),
            url: self.url,
            method: self.method,
            headers: self.headers,
            body: self.body,
            completed: self.completed.is_some(),
            failed: self.failed.is_some(),
            offline: self.offline.is_some(),
            disk: self.disk.is_some(),
            lang: lang().code().into(),
        };
        (hook, self.forget_headers.is_some())
    }
}

pub async fn save_webhook(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<WebhookForm>) -> Response {
    let (typed, forget) = f.typed();
    // Unreadable settings: start from scratch, the headers will have to be entered.
    let known = Webhook::saved(&st.store).unwrap_or_default();
    let new = match typed.clone().checked(known.as_ref(), forget) {
        // Turning it off always works, even if the input is incomplete.
        Err(_) if !typed.enabled => Ok(Webhook { enabled: false, ..known.unwrap_or_else(Webhook::offered) }),
        checked => checked,
    };
    match new.and_then(|new| new.save(&st.store)) {
        Ok(()) => Redirect::to("/settings?saved=webhook#webhook").into_response(),
        Err(e) => {
            let hook_error = Some(t!("Nothing was saved: {0}", told(&e)));
            page(&st, Shown { hook: Some(typed), hook_error, ..Shown::default() })
        }
    }
}

/// Sends a message with what is typed, saved or not.
pub async fn test_webhook(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<WebhookForm>) -> Response {
    let (typed, forget) = f.typed();
    let known = Webhook::saved(&st.store).unwrap_or_default();
    let sent = async { typed.checked(known.as_ref(), forget)?.test().await }.await;
    render(match sent {
        Ok(code) => TestResult::passed(t!("Sent: the address answered HTTP {0}", code), None),
        Err(e) => TestResult::failed(told(&e)),
    })
}

/// An empty address removes it.
pub async fn save_source(
    _: ManagesSettings,
    State(st): State<AppState>,
    Path(app): Path<App>,
    Form(f): Form<Access>,
) -> Response {
    let url = f.url.clone();
    let known = Access::saved(&st.store, app).unwrap_or_default();
    let done = if url.trim().is_empty() {
        st.store.delete_setting(app.code())
    } else {
        f.checked(known.as_ref()).and_then(|access| Source::new(app, access).save(&st.store))
    };
    match done {
        Ok(()) => Redirect::to(&format!("/settings?saved={}#indexers", app.code())).into_response(),
        Err(e) => {
            let source = Some((app, url, t!("Nothing was saved: {0}", told(&e))));
            page(&st, Shown { source, ..Shown::default() })
        }
    }
}

/// Asks for the indexers with what is typed, saved or not.
pub async fn test_source(
    _: ManagesSettings,
    State(st): State<AppState>,
    Path(app): Path<App>,
    Form(f): Form<Access>,
) -> Response {
    let known = Access::saved(&st.store, app).unwrap_or_default();
    let count = async { Source::new(app, f.checked(known.as_ref())?).test().await }.await;
    render(match count {
        Ok(n) => TestResult::passed(t!("Connected"), Some(tn!(n, "{0} indexer enabled|{0} indexers enabled", n))),
        Err(e) => TestResult::failed(told(&e)),
    })
}

async fn check(st: &AppState, f: OidcForm) -> Result<(OidcConfig, bool)> {
    // Unreadable settings: start from scratch, the secret will have to be entered.
    let known = known_oidc(st).unwrap_or_default().map(|k| k.cfg);
    let cfg = f.into_config(known)?;
    let client_ok = oidc::check(st, &cfg).await?;
    Ok((cfg, client_ok))
}

/// Claim field: a list from the issuer when it gives one, free text otherwise.
pub async fn oidc_lists(_: ManagesSettings, State(st): State<AppState>, ListForm(f): ListForm<OidcForm>) -> Response {
    // Nothing typed yet, or not an address: nothing to ask.
    let offered = match normalize_url(&f.issuer) {
        Ok(issuer) => Some(oidc::offered(&st, &issuer).await.ok()),
        Err(_) => None,
    };
    render(lists(&f.groups_claim(), offered))
}

/// Most a list shows: a provider can publish dozens of claims.
const LIST_MAX: usize = 40;

/// `offered`: `None` when the issuer was not asked, `Some(None)` when it gave nothing.
fn lists(claim: &str, offered: Option<Option<oidc::Discovery>>) -> OidcLists {
    let asked = offered.is_some();
    let d = offered.flatten();
    let claim_now = Some(claim).filter(|c| !c.is_empty()).unwrap_or(OidcConfig::GROUPS_CLAIM).to_string();
    // What is saved stays offered, even if the issuer doesn't list it.
    let merge = |offered: Option<Vec<String>>, kept: &[String]| {
        offered.filter(|l| !l.is_empty()).map(|l| {
            let mut all: Vec<String> = Vec::new();
            for s in kept.iter().chain(l.iter().take(LIST_MAX)) {
                if !s.trim().is_empty() && !all.contains(s) {
                    all.push(s.clone());
                }
            }
            all
        })
    };
    OidcLists {
        claims: merge(d.and_then(|d| d.claims_supported), std::slice::from_ref(&claim_now)),
        claim: claim_now,
        claim_text: claim.into(),
        asked,
    }
}

pub async fn test_oidc(_: ManagesSettings, State(st): State<AppState>, ListForm(f): ListForm<OidcForm>) -> Response {
    let (cfg, client_ok) = match check(&st, f).await {
        Ok(checked) => checked,
        Err(e) => return render(TestResult::failed(told(&e))),
    };
    let message = if client_ok {
        t!("The provider responds and recognises the client ID and secret")
    } else {
        t!("The provider responds, but did not confirm the client ID and secret")
    };
    // A scope the provider does not list is often a typo; it may still be accepted, so only a warning.
    let unlisted = oidc::unlisted_scopes(&st, &cfg).await;
    let detail = (!unlisted.is_empty()).then(|| t!("Scopes the provider does not list: {0}", unlisted.join(" ")));
    render(TestResult::passed(message, detail))
}

pub async fn save_oidc(_: ManagesSettings, State(st): State<AppState>, ListForm(f): ListForm<OidcForm>) -> Response {
    let fields = f.fields();
    let outcome = async {
        let new = if fields.enabled {
            SavedOidc { enabled: true, cfg: check(&st, f).await?.0 }
        } else {
            // Turning SSO off always works, even if the provider is down or the input incomplete.
            let known = known_oidc(&st).unwrap_or_default().map(|k| k.cfg);
            let cfg = f.into_config(known.clone()).ok().or(known).unwrap_or_default();
            SavedOidc { enabled: false, cfg }
        };
        st.store.set_setting(OIDC, &serde_json::to_string(&new)?)
    }
    .await;
    match outcome {
        Ok(()) => {
            tracing::info!(enabled = fields.enabled, issuer = %fields.issuer, "OpenID Connect settings saved");
            Redirect::to("/settings?saved=oidc#oidc").into_response()
        }
        Err(e) => page(
            &st,
            Shown { oidc: Some(fields), oidc_error: Some(t!("Nothing was saved: {0}", told(&e))), ..Shown::default() },
        ),
    }
}

/// Forgets the saved settings: the environment variables take over again.
pub async fn reset_oidc(_: ManagesSettings, State(st): State<AppState>) -> Response {
    match st.store.delete_setting(OIDC) {
        Ok(()) => Redirect::to("/settings?saved=oidc#oidc").into_response(),
        Err(e) => server_error(e),
    }
}

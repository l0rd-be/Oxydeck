//! Signed-in account and its preferences: language, theme, units and display name.
//!
//! `identify` sets the account for each request; the rest of the code reads it with `me()`.
//! Each account has its own preferences, kept in the database: they follow it from one device to another.
use anyhow::{Context, Result, bail};
use axum::{
    Form,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, PrivateCookieJar, SameSite};
use serde::{Deserialize, Serialize};

use super::{
    AppState,
    access::ManagesSettings,
    auth,
    pages::{nav, own_update, server_error},
    render,
    views::{AccountPage, Look, TestResult},
};
use crate::{
    authz::{Access, Action},
    i18n::{self, Lang, msg, t, told},
    options,
    store::Account,
    units,
};

/// Also keeps the language in the browser, for the login page.
const LANG_COOKIE: &str = "oxydeck_lang";
const NAME_MAX: usize = 64;

/// Accepted values, defined in `app.css`. The first is used if nothing is saved.
const THEMES: &[&str] = &["dark", "light", "system"];
/// Offered colours: name kept in the database and starting colour. The first is used if nothing is saved.
/// To remove one: its line here and in `accents`, and any setting for it in `app.css`.
const ACCENTS: &[(&str, &str)] = &[
    ("rust", "#b7410e"),
    ("orange", "#f08a00"),
    ("red", "#c8193a"),
    ("green", "#237a38"),
    ("blue", "#1f5fbf"),
    ("violet", "#6d4bc9"),
    ("cyan", "#007494"),
];

/// History rows per page, to choose from. The second is used if nothing is saved.
pub const PER_PAGE: [u64; 3] = [10, 20, 50];

/// Main colour: one of the offered ones, or a free colour. The stylesheet derives all the others from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Accent {
    /// Name kept in the database; "custom" for a free colour.
    pub name: &'static str,
    /// Starting colour, always `#rrggbb`: it ends up in the page.
    pub pick: String,
}

impl Accent {
    /// A known name or `#rrggbb`, and nothing else.
    fn parse(value: &str) -> Option<Self> {
        if let Some((name, pick)) =
            ACCENTS.iter().find(|(name, pick)| *name == value || pick.eq_ignore_ascii_case(value))
        {
            return Some(Accent { name, pick: pick.to_string() });
        }
        let digits = value.strip_prefix('#')?;
        let ok = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| Accent { name: "custom", pick: value.to_ascii_lowercase() })
    }

    /// What is kept in the database.
    fn saved(&self) -> &str {
        if self.name == "custom" { &self.pick } else { self.name }
    }
}

/// Choices to display: (value, label).
pub fn themes() -> [(&'static str, String); 3] {
    [("system", t!("System")), ("light", t!("Light")), ("dark", t!("Dark"))]
}

/// Offered colours to display: (name, colour, label).
pub fn accents() -> impl Iterator<Item = (&'static str, &'static str, String)> {
    let labels = [t!("Rust"), t!("Orange"), t!("Red"), t!("Green"), t!("Blue"), t!("Violet"), t!("Cyan")];
    ACCENTS.iter().zip(labels).map(|((name, pick), label)| (*name, *pick, label))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Local account in the database.
    Database,
    /// Local account set by the environment.
    Environment,
    /// Account of the OpenID Connect provider.
    Sso,
    /// `AUTH=none`: no account, shared preferences.
    #[default]
    Open,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    lang: Option<String>,
    theme: Option<String>,
    accent: Option<String>,
    name: Option<String>,
    per_page: Option<u64>,
    units: Option<String>,
    /// Oxydeck update to stop reporting: that one, not the following ones.
    hidden_update: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Me {
    pub kind: Kind,
    /// Login identifier: it never changes.
    pub login: String,
    /// Display name.
    pub name: String,
    /// Account in the database; none for the environment's and without login.
    pub account: Option<Account>,
    pub access: Access,
    key: String,
    prefs: Prefs,
}

impl Me {
    /// `id` designates the account among those of its kind, to find its preferences.
    pub fn new(kind: Kind, login: &str, name: &str, id: &str) -> Self {
        let key = match kind {
            Kind::Database => local_key(id),
            Kind::Environment => format!("prefs:env:{id}"),
            Kind::Sso => sso_key(id),
            Kind::Open => "prefs:open".into(),
        };
        let access = match kind {
            Kind::Environment | Kind::Open => Access::admin(),
            // No rights until `stored` has given those from the database.
            Kind::Database | Kind::Sso => Access::default(),
        };
        Me { kind, login: login.into(), name: name.into(), account: None, access, key, prefs: Prefs::default() }
    }

    /// Account in the database, with the rights read for this request.
    pub fn stored(self, account: Account, access: Access) -> Self {
        Me { account: Some(account), access, ..self }
    }

    /// Action on the installation; for an instance, see `access`.
    pub fn can(&self, action: Action) -> bool {
        self.access.can(action)
    }

    /// Pause, limit, add, delete… on this instance.
    pub fn can_control(&self, instance: i64) -> bool {
        self.access.can_on(Action::Control, instance)
    }

    /// The name of an OpenID Connect account belongs to the provider.
    pub fn can_rename(&self) -> bool {
        matches!(self.kind, Kind::Database | Kind::Environment)
    }

    /// Only the password of an account created in Oxydeck can change: the others are kept elsewhere.
    pub fn can_change_password(&self) -> bool {
        self.kind == Kind::Database
    }

    pub fn is_sso(&self) -> bool {
        self.kind == Kind::Sso
    }

    pub fn is_open(&self) -> bool {
        self.kind == Kind::Open
    }

    /// What the account icon says, on hover and to screen readers.
    pub fn label(&self) -> String {
        if self.is_open() { t!("My preferences") } else { t!("{0}'s account", self.name) }
    }

    fn load(st: &AppState, jar: &PrivateCookieJar) -> Option<Me> {
        let mut me = if st.cfg.auth_none { Me::new(Kind::Open, "", "", "") } else { auth::session(jar, st)? };
        let saved =
            st.store.setting(&me.key).and_then(|json| Ok(json.map(|j| serde_json::from_str(&j)).transpose()?));
        me.prefs = saved
            .unwrap_or_else(|e| {
                tracing::error!("unreadable preferences: {e:#}");
                None
            })
            .unwrap_or_default();
        if let Some(name) = me.prefs.name.clone().filter(|_| me.can_rename()) {
            me.name = name;
        }
        Some(me)
    }
}

/// Preferences of a local account in the database: they leave with it, so they do not pass to a future namesake.
pub fn local_key(login: &str) -> String {
    format!("prefs:local:{login}")
}

pub fn sso_key(subject: &str) -> String {
    format!("prefs:sso:{subject}")
}

tokio::task_local! {
    static ME: Option<Me>;
}

/// Account of the current request; `None` if nobody is signed in.
pub fn me() -> Option<Me> {
    ME.try_with(Clone::clone).ok().flatten()
}

/// Sets the account, its units, and the language:
/// the one the person chose, otherwise their browser's.
pub async fn identify(
    State(st): State<AppState>,
    private: PrivateCookieJar,
    jar: CookieJar,
    req: Request,
    next: Next,
) -> Response {
    if req.uri().path().starts_with("/assets/") || req.uri().path() == super::HEALTH {
        return next.run(req).await;
    }
    let me = Me::load(&st, &private);
    let chosen = match &me {
        Some(me) => me.prefs.lang.clone(),
        None => jar.get(LANG_COOKIE).map(|c| c.value().to_string()),
    };
    let chosen = chosen.and_then(|code| Lang::parse(&code));
    let accepted = req.headers().get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let lang = chosen.unwrap_or_else(|| Lang::detect(accepted));
    let app = options::scope(options::saved(&st.store, st.cfg.poll), next.run(req));
    let mine = me.as_ref().and_then(|m| m.prefs.units.as_deref()).and_then(units::Units::parse);
    let app = units::scope(mine.unwrap_or_default(), app);
    ME.scope(me, i18n::scope(lang, chosen.is_some(), app)).await
}

/// Theme of the signed-in person. Without a choice of their own, or before login: the first of each list.
pub fn look() -> Look {
    let prefs = me().map(|m| m.prefs).unwrap_or_default();
    let (theme, accent) = (prefs.theme.unwrap_or_default(), prefs.accent.unwrap_or_default());
    Look {
        theme: THEMES.iter().copied().find(|t| *t == theme).unwrap_or(THEMES[0]),
        accent: Accent::parse(&accent).or_else(|| Accent::parse(ACCENTS[0].0)).expect("the first colour is known"),
    }
}

/// History rows per page: the requested ones if that choice exists, otherwise the account's.
pub fn per_page(asked: Option<&str>) -> u64 {
    let known = |n: &u64| PER_PAGE.contains(n);
    asked
        .and_then(|n| n.parse().ok())
        .filter(known)
        .or_else(|| me()?.prefs.per_page.filter(known))
        .unwrap_or(PER_PAGE[1])
}

pub fn save_per_page(st: &AppState, per: u64) -> Result<()> {
    update(st, |p| p.per_page = Some(per))
}

pub fn hidden_update() -> Option<String> {
    me()?.prefs.hidden_update
}

#[derive(Deserialize)]
pub struct HideForm {
    hide: String,
}

/// Hides the reported update. Any other value has no effect: nothing unknown is kept.
pub async fn hide_update(_: ManagesSettings, State(st): State<AppState>, Form(f): Form<HideForm>) -> Response {
    let Some(shown) = own_update(&st).filter(|u| u.version == f.hide) else { return StatusCode::OK.into_response() };
    match update(&st, |p| p.hidden_update = Some(shown.version)) {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => server_error(e),
    }
}

/// Changes the preferences of the signed-in account, and of no other.
fn update(st: &AppState, change: impl FnOnce(&mut Prefs)) -> Result<()> {
    let mut me = me().context(msg!("account not found"))?;
    change(&mut me.prefs);
    st.store.set_setting(&me.key, &serde_json::to_string(&me.prefs)?)
}

// ---- "My preferences" page ----

/// What the page shows in addition to the preferences.
#[derive(Default)]
struct Shown {
    /// Name typed, when it was refused.
    name: Option<String>,
    name_error: Option<String>,
    password_error: Option<String>,
    /// "name" or "password".
    saved: String,
}

fn page(st: &AppState, shown: Shown) -> Response {
    let nav = nav(st, "account");
    let status = if shown.name_error.is_some() || shown.password_error.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    let name = shown.name.unwrap_or_else(|| nav.me.name.clone());
    let (error, password_error, saved) = (shown.name_error, shown.password_error, shown.saved);
    (status, render(AccountPage { nav, name, error, password_error, saved })).into_response()
}

#[derive(Deserialize)]
pub struct Saved {
    #[serde(default)]
    saved: String,
}

pub async fn show(State(st): State<AppState>, Query(q): Query<Saved>) -> Response {
    page(&st, Shown { saved: q.saved, ..Shown::default() })
}

#[derive(Deserialize)]
pub struct LangForm {
    lang: String,
}

pub async fn save_lang(
    State(st): State<AppState>,
    jar: CookieJar,
    headers: HeaderMap,
    Form(f): Form<LangForm>,
) -> Response {
    let lang = Lang::parse(&f.lang);
    if lang.is_none() && f.lang != "auto" {
        return (StatusCode::UNPROCESSABLE_ENTITY, t!("unknown language")).into_response();
    }
    if let Err(e) = update(&st, |p| p.lang = lang.map(|l| l.code().to_string())) {
        return server_error(e);
    }
    let cookie = Cookie::build((LANG_COOKIE, lang.map_or("", Lang::code)))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(st.cfg.secure_cookies());
    let jar = match lang {
        Some(_) => jar.add(cookie.max_age(cookie::time::Duration::days(365))),
        None => jar.remove(cookie),
    };
    (jar, Redirect::to(&back(&headers))).into_response()
}

/// Page a menu choice came from. Rebuilt from the known pages, and from them only:
/// it cannot lead elsewhere, nor to an address a plain link would not open.
fn back(headers: &HeaderMap) -> String {
    let url = headers.get(header::REFERER).and_then(|v| v.to_str().ok()).and_then(|v| reqwest::Url::parse(v).ok());
    let Some(url) = url else { return "/".into() };
    let parts: Vec<&str> = url.path().split('/').filter(|p| !p.is_empty()).collect();
    match parts[..] {
        ["history"] => format!("/history?{}", url.query().unwrap_or_default()).trim_end_matches('?').into(),
        ["instances", id] | ["instances", id, "edit"] if id.parse::<i64>().is_ok() => {
            format!("/{}", parts.join("/"))
        }
        [page @ ("instances" | "users" | "settings" | "account"), ..] => format!("/{page}"),
        _ => "/".into(),
    }
}

#[derive(Deserialize)]
pub struct NameForm {
    name: String,
}

/// Display name to save; if empty, fall back to the login identifier.
fn check_name(raw: &str) -> Result<Option<String>> {
    let name = raw.trim();
    if name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        bail!(msg!("the display name must fit on one line, with at most {0} characters", NAME_MAX));
    }
    Ok((!name.is_empty()).then(|| name.to_string()))
}

pub async fn save_name(State(st): State<AppState>, Form(f): Form<NameForm>) -> Response {
    if !me().is_some_and(|m| m.can_rename()) {
        return (StatusCode::FORBIDDEN, t!("The name comes from the OpenID Connect provider")).into_response();
    }
    match check_name(&f.name).and_then(|name| update(&st, |p| p.name = name)) {
        Ok(()) => Redirect::to("/account?saved=name").into_response(),
        Err(e) => page(&st, Shown { name: Some(f.name), name_error: Some(told(&e)), ..Shown::default() }),
    }
}

#[derive(Deserialize)]
pub struct PasswordForm {
    current: String,
    password: String,
    confirm: String,
}

/// New password of the signed-in local account. Its other sessions end; this one is opened again.
pub async fn save_password(State(st): State<AppState>, jar: PrivateCookieJar, Form(f): Form<PasswordForm>) -> Response {
    let Some(me) = me().filter(Me::can_change_password) else {
        return (StatusCode::FORBIDDEN, t!("This account's password is not kept by Oxydeck")).into_response();
    };
    let run = async {
        let (user, hash) = st.store.find_user(&me.login)?.context(msg!("account not found"))?;
        if !auth::check(f.current, hash).await? {
            tracing::warn!(user = %user.username, "password change refused");
            bail!(msg!("the current password is wrong"));
        }
        if f.password != f.confirm {
            bail!(msg!("the two passwords don't match"));
        }
        let hash = auth::hash_new(f.password).await?;
        st.store.set_user_password(user.id, &hash)?;
        tracing::info!(user = %user.username, "password changed");
        Ok(hash)
    };
    match run.await {
        Ok(hash) => {
            let jar = auth::with_local_session(jar, &st, &me.login, &hash);
            (jar, Redirect::to("/account?saved=password")).into_response()
        }
        Err(e) => page(&st, Shown { password_error: Some(told(&e)), ..Shown::default() }),
    }
}

#[derive(Deserialize)]
pub struct UnitsForm {
    units: String,
}

/// Units of this account only.
pub async fn save_units(State(st): State<AppState>, Form(f): Form<UnitsForm>) -> Response {
    let Some(units) = units::Units::parse(&f.units) else {
        return (StatusCode::UNPROCESSABLE_ENTITY, t!("unknown unit")).into_response();
    };
    match update(&st, |p| p.units = Some(units.code().to_string())) {
        Ok(()) => Redirect::to("/account").into_response(),
        Err(e) => server_error(e),
    }
}

#[derive(Deserialize)]
pub struct LookForm {
    theme: Option<String>,
    accent: Option<String>,
}

/// Theme or colour, each without touching the other. The page already applied it on screen: empty reply if all is well,
/// with the time it was saved. A page made before that, fetched ahead or found again with Back, still has the old theme.
pub async fn save_look(State(st): State<AppState>, Form(f): Form<LookForm>) -> Response {
    let accent = f.accent.as_deref().map(Accent::parse);
    if f.theme.as_deref().is_some_and(|t| !THEMES.contains(&t)) || accent == Some(None) {
        return (StatusCode::UNPROCESSABLE_ENTITY, t!("unknown theme")).into_response();
    }
    let change = |p: &mut Prefs| {
        p.theme = f.theme.or(p.theme.take());
        p.accent = accent.flatten().map(|a| a.saved().to_string()).or(p.accent.take());
    };
    match update(&st, change) {
        Ok(()) => [("x-at", crate::hub::now_ms().to_string())].into_response(),
        Err(e) => render(TestResult::failed(t!("Theme not saved: {0}", told(&e)))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_names_and_strict_hex_are_colours() {
        for (value, name, pick) in [
            ("rust", "rust", "#b7410e"),
            ("blue", "blue", "#1f5fbf"),
            ("violet", "violet", "#6d4bc9"),
            ("cyan", "cyan", "#007494"),
            ("#Ffee00", "custom", "#ffee00"),
            ("#000000", "custom", "#000000"),
            // The exact colour of an offered colour: that is it.
            ("#F08A00", "orange", "#f08a00"),
        ] {
            let accent = Accent::parse(value).unwrap();
            assert_eq!((accent.name, accent.pick.as_str()), (name, pick), "{value}");
            assert_eq!(Accent::parse(accent.saved()), Some(accent), "read back as is");
        }
        for bad in [
            "",
            "custom",
            "Rust",
            "rose",
            "#fff",
            "ffee00",
            "#ffee0",
            "#ffee000",
            "#ffee0g",
            " #ffee00",
            "#ffee00;",
            "#ffee0é",
            "red;--x:1",
            r#"#ff"><b>"#,
            "url(x)",
        ] {
            assert_eq!(Accent::parse(bad), None, "{bad}");
        }
    }

    // ---- Colours derived from the chosen colour: same calculations as `app.css`, with the numbers read from that file ----

    type Rgb = [f64; 3];
    /// OKLCH: lightness, chroma, hue in degrees.
    type Lch = [f64; 3];

    fn mul(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
        m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }

    /// `#rrggbb` to linear sRGB.
    fn linear(hex: &str) -> Rgb {
        [1, 3, 5].map(|i| {
            let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
    }

    fn lab(rgb: Rgb) -> [f64; 3] {
        let lms = mul(
            [
                [0.4122214708, 0.5363325363, 0.0514459929],
                [0.2119034982, 0.6806995451, 0.1073969566],
                [0.0883024619, 0.2817188376, 0.6299787005],
            ],
            rgb,
        );
        mul(
            [
                [0.2104542553, 0.793617785, -0.0040720468],
                [1.9779984951, -2.428592205, 0.4505937099],
                [0.0259040371, 0.7827717662, -0.808675766],
            ],
            lms.map(f64::cbrt),
        )
    }

    fn lch(rgb: Rgb) -> Lch {
        let [l, a, b] = lab(rgb);
        [l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
    }

    /// To linear sRGB, clamped to what a screen displays.
    fn shown([l, c, h]: Lch) -> Rgb {
        let (sin, cos) = h.to_radians().sin_cos();
        let lms = mul(
            [
                [1.0, 0.3963377774, 0.2158037573],
                [1.0, -0.1055613458, -0.0638541728],
                [1.0, -0.0894841775, -1.291485548],
            ],
            [l, c * cos, c * sin],
        );
        mul(
            [
                [4.0767416621, -3.3077115913, 0.2309699292],
                [-1.2684380046, 2.6097574011, -0.3413193965],
                [-0.0041960863, -0.7034186147, 1.707614701],
            ],
            lms.map(|x| x.powi(3)),
        )
        .map(|x| x.clamp(0.0, 1.0))
    }

    fn luminance(c: Rgb) -> f64 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    /// Difference as seen by a person: typical vision, then the two most common colour blindnesses (Machado 2009).
    fn distance(a: Rgb, b: Rgb) -> f64 {
        [
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
            [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.01182, 0.04294, 0.968881]],
        ]
        .into_iter()
        .map(|eye| {
            let seen = |c: Rgb| lab(mul(eye, c).map(|x| x.clamp(0.0, 1.0)));
            let (p, q) = (seen(a), seen(b));
            100.0 * p.iter().zip(q).map(|(x, y)| (x - y).powi(2)).sum::<f64>().sqrt()
        })
        .fold(f64::MAX, f64::min)
    }

    #[test]
    fn any_colour_stays_readable_in_both_themes() {
        let css = include_str!("../../assets/app.css");
        let rule = css.split("[data-accent] {").nth(1).unwrap().split("\n}").next().unwrap();
        let find = |pattern: &str| -> Vec<f64> {
            let found = regex::Regex::new(pattern)
                .unwrap()
                .captures(rule)
                .unwrap_or_else(|| panic!("{pattern} missing from app.css"));
            found.iter().skip(1).map(|n| n.unwrap().as_str().parse().unwrap()).collect()
        };
        let accent = find(r"--accent: light-dark\(oklch\(from var\(--pick\) min\(l, ([\d.]+)\).*?max\(l, ([\d.]+)\)");
        let link = find(r"--link: light-dark\(oklch\(from var\(--accent\) min\(l, ([\d.]+)\)")[0];
        let fill = find(r"--fill: light-dark\(oklch\(from var\(--pick\) min\(l, ([\d.]+)\).*?max\(l, ([\d.]+)\)");
        let switch = find(r"--on-fill: .*?\(([\d.]+) -")[0];
        let up = find(
            r"oklch\(from var\(--pick\) ([\d.]+) ([\d.]+) calc\(257 - 213 \* clamp\(0, \(h - ([\d.]+)\) \* 1e4, 1\) \* clamp\(0, \(([\d.]+) - h\)[^\n]*\n\s*oklch\(from var\(--pick\) ([\d.]+) ([\d.]+)",
        );

        let darker = |[l, c, h]: Lch, cap: f64| [l.min(cap), c * (cap / l).min(1.0), h];
        let white = [1.0; 3];
        let card = shown([0.205, 0.0, 0.0]);
        let mut all = vec!["#ffffff".to_string(), "#000000".into(), "#ffffcc".into(), "#808080".into()];
        all.extend(ACCENTS.iter().map(|(_, pick)| pick.to_string()));
        let steps = || (0..=255u32).step_by(15);
        all.extend(
            steps().flat_map(|r| steps().flat_map(move |g| steps().map(move |b| format!("#{r:02x}{g:02x}{b:02x}")))),
        );
        for hex in all {
            let pick = lch(linear(&hex));
            let [l, c, h] = pick;
            let light = darker(pick, accent[0]);
            let dark = [l.max(accent[1]), c * ((1.0 - accent[1]) / (1.0 - l)).sqrt().min(1.0), h];
            // Icons and curves: 3. Text: 4.5.
            assert!(contrast(shown(light), white) >= 3.0, "{hex}: icon on light");
            assert!(contrast(shown(darker(light, link)), white) >= 4.5, "{hex}: text on light");
            assert!(contrast(shown(dark), card) >= 4.5, "{hex}: on dark");
            // Buttons: black or white text, and a hover that moves away from that text.
            for fill in [[l.min(fill[0]), c, h], [l.max(fill[1]), c, h]] {
                let fill = shown(fill);
                let text = if luminance(fill) < switch { white } else { [0.0; 3] };
                assert!(contrast(fill, text) >= 4.5, "{hex}: button");
            }
            // The two curves, download and upload.
            let hue = if h > up[2] && h < up[3] { 257.0 - 213.0 } else { 257.0 };
            for (down, sent) in [(light, [up[0], up[1], hue]), (dark, [up[4], up[5], hue])] {
                let gap = distance(shown(down), shown(sent));
                assert!(gap >= 8.0, "{hex}: upload too close to download ({gap:.1})");
            }
        }
    }
}

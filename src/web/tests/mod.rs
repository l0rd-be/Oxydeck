//! The pages and the actions, through the real routes.
use super::*;
use crate::authz::{Access, Role};
use crate::config::Config;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use std::time::Duration;
use tower::ServiceExt;

mod dialogs;
mod downloads;
mod roles;
mod search;

fn app(auth_none: bool) -> (Router, AppState) {
    let mut cfg = Config::for_tests();
    cfg.auth_none = auth_none;
    let store = Store::in_memory(&cfg.secret_key).unwrap();
    let st = AppState::new(cfg, store, Hub::new(Duration::from_secs(3600)));
    (router(st.clone()), st)
}

async fn body(r: Response) -> String {
    String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

fn form(uri: &str, body: &str) -> Request<Body> {
    Request::post(uri)
        .header("origin", "http://localhost:8080")
        .header("accept-language", "fr")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// A file asked at the address the pages give is kept by the browser: that address changes at each start.
/// A debug build reads the files again at each request, so nothing of it is kept.
#[test]
fn static_files_are_kept_only_at_their_versioned_address() {
    const KEPT: &str = "public, max-age=31536000, immutable";
    for (path, versioned, reread, policy) in [
        ("app.css", true, false, KEPT),
        ("app.css", false, false, "no-cache"),
        ("app.css", true, true, "no-cache"),
        ("fonts/inter-0123.woff2", false, true, KEPT),
    ] {
        assert_eq!(cache_policy(path, versioned, reread), policy, "{path} {versioned} {reread}");
    }
}

/// Without its version a file is "no-cache", and the browser fetches it whole at every page: that was the blank
/// screen between two pages, htmx and uPlot coming again each time. Read in the templates, to cover every page.
#[test]
fn templates_give_every_static_file_its_versioned_address() {
    let mut seen = 0;
    for entry in std::fs::read_dir("templates").unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for file in text.split("\"/assets/").skip(1).map(|s| s.split('"').next().unwrap()) {
            seen += 1;
            let kept = file.starts_with("fonts/") || file.contains("?v={{ crate::web::asset_v() }}");
            assert!(kept, "{}: {file}", path.display());
        }
    }
    assert!(seen > 10, "{seen}");
}

/// Nothing of a page stays in the browser's storage after sign-out.
#[tokio::test]
async fn pages_stay_out_of_the_storage_of_the_browser() {
    let (app, _) = app(true);
    let page = body(app.oneshot(get_req("/")).await.unwrap()).await;
    assert!(page.contains(r#"<body hx-history="false""#));
}

/// Enter in the field of a limit sends what was typed: no preset shares its form, so none is the default button.
#[tokio::test]
async fn enter_in_a_limit_field_applies_what_was_typed() {
    let (app, _) = app(true);
    let f = "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on";
    app.clone().oneshot(form("/instances", f)).await.unwrap();
    let page = body(app.clone().oneshot(get_req("/instances/1")).await.unwrap()).await;
    let forms: Vec<&str> = page.split("<form").filter(|f| f.contains(r#"name="custom""#)).collect();
    assert_eq!(forms.len(), 1, "one limit on SABnzbd");
    let form = forms[0].split_once("</form>").unwrap().0;
    assert!(form.contains(r#"name="dir""#) && !form.contains(r#"name="speed""#), "{form}");
    assert_eq!(page.matches(r#"name="speed""#).count(), 6, "the presets are still there");
}

/// The text read for the colour sliders keeps the two places that nav.js fills in.
#[tokio::test]
async fn the_colour_sliders_have_their_text() {
    let (app, _) = app(true);
    let page = body(app.clone().oneshot(get_req("/")).await.unwrap()).await;
    let text = page.split(r#"data-text-shade=""#).nth(1).unwrap().split_once('"').unwrap().0;
    assert!(text.contains("{0}") && text.contains("{1}"), "{text}");
}

/// Fonts are served by Oxydeck, cached by the browser, and preloaded at the exact URL the stylesheet asks for.
#[tokio::test]
async fn the_fonts_are_local_cached_and_preloaded() {
    let (app, _) = app(false);
    let get = async |uri: String| app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    let css = body(get("/assets/app.css".into()).await).await;
    assert!(!css.contains("//fonts.") && !css.contains("@import"));
    // Two variables, and the font names nowhere else: their declaration, then the variable.
    for name in ["\"Inter\"", "\"Bricolage Grotesque\""] {
        assert_eq!(css.matches(name).count(), 2, "{name}");
    }
    let login = body(get("/login".into()).await).await;
    let urls: Vec<_> = css.split("src: url(\"").skip(1).map(|s| s.split_once('"').unwrap().0).collect();
    assert_eq!((urls.len(), login.matches(r#"as="font""#).count()), (2, 2));
    for (url, licence) in urls.into_iter().zip(["inter", "bricolage-grotesque"]) {
        assert!(url.starts_with(&format!("/assets/fonts/{licence}-")), "{url}");
        assert!(
            login.contains(&format!(r#"<link rel="preload" href="{url}" as="font" type="font/woff2" crossorigin>"#)),
            "{url}"
        );
        let font = get(url.into()).await;
        assert_eq!(font.status(), StatusCode::OK);
        assert_eq!(font.headers()["content-type"], "font/woff2");
        assert!(font.headers()["cache-control"].to_str().unwrap().contains("immutable"));
        let bytes = axum::body::to_bytes(font.into_body(), usize::MAX).await.unwrap();
        assert!(bytes.starts_with(b"wOF2") && bytes.len() < 80_000, "{url} : {}", bytes.len());
        assert_eq!(get(format!("/assets/LICENSE-{licence}.txt")).await.status(), StatusCode::OK);
    }
    // Other files may change without changing name.
    assert_eq!(get("/assets/app.css".into()).await.headers()["cache-control"], "no-cache");
}

#[tokio::test]
async fn pages_need_login() {
    let (app, _) = app(false);
    let r = app.clone().oneshot(Request::get("/").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()["location"], "/login");
    let r = app.oneshot(Request::get("/assets/app.css").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn login_sets_cookie_and_opens_dashboard() {
    let (app, _) = app(false);
    let bad = app.clone().oneshot(form("/login", "username=admin&password=nope")).await.unwrap();
    assert!(bad.headers().get("set-cookie").is_none());
    let r = app.clone().oneshot(form("/login", "username=admin&password=secret")).await.unwrap();
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let r = app.oneshot(Request::get("/").header("cookie", cookie).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(body(r).await.contains("Oxydeck"));
}

#[tokio::test]
async fn remember_me_lengthens_the_session() {
    let (app, _) = app(false);
    for (extra, seconds) in [("", 12 * 3600), ("&remember=on", 30 * 24 * 3600)] {
        let r = app.clone().oneshot(form("/login", &format!("username=admin&password=secret{extra}"))).await.unwrap();
        let cookie = r.headers()["set-cookie"].to_str().unwrap();
        assert!(cookie.contains(&format!("Max-Age={seconds}")), "{cookie}");
    }
    // The environment account changes its password: its sessions are dropped.
    let cookie = cookie_of(&app.oneshot(form("/login", "username=admin&password=secret&remember=on")).await.unwrap());
    let mut cfg = Config::for_tests();
    cfg.admin_password_hash = Some(auth::hash_password("other").unwrap());
    let store = Store::in_memory(&cfg.secret_key).unwrap();
    let app = router(AppState::new(cfg, store, Hub::new(Duration::from_secs(3600))));
    assert_eq!(send(&app, get_req("/"), &cookie).await.headers()["location"], "/login");
}

#[tokio::test]
async fn post_without_origin_is_forbidden() {
    let (app, _) = app(true);
    let mut req = form("/instances", "kind=sabnzbd&name=x&base_url=https://x&secret=k");
    req.headers_mut().remove("origin");
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
    let mut req = form("/instances", "kind=sabnzbd&name=x&base_url=https://x&secret=k");
    req.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn secret_is_never_rendered() {
    let (app, st) = app(true);
    let r = app
        .clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=https://sab.example&secret=TOPSECRET"))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let id = st.store.list().unwrap()[0].id;
    for uri in ["/instances".to_string(), format!("/instances/{id}/edit"), format!("/instances/{id}"), "/".into()] {
        let r = app.clone().oneshot(Request::get(&uri).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{uri}");
        assert!(!body(r).await.contains("TOPSECRET"), "{uri}");
    }
}

fn cookie_of(r: &Response) -> String {
    r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
}

async fn send(app: &Router, mut req: Request<Body>, cookie: &str) -> Response {
    req.headers_mut().insert("cookie", cookie.parse().unwrap());
    app.clone().oneshot(req).await.unwrap()
}

fn fresh_app() -> (Router, AppState) {
    let mut cfg = Config::for_tests();
    (cfg.admin_user, cfg.admin_password_hash) = (None, None);
    let store = Store::in_memory(&cfg.secret_key).unwrap();
    let st = AppState::new(cfg, store, Hub::new(Duration::from_secs(3600)));
    (router(st.clone()), st)
}

fn get_req(uri: &str) -> Request<Body> {
    Request::get(uri).header("accept-language", "fr").body(Body::empty()).unwrap()
}

#[tokio::test]
async fn setup_wizard_creates_admin_then_closes() {
    let (app, st) = fresh_app();
    for uri in ["/", "/login", "/setup/instance", "/users"] {
        let r = app.clone().oneshot(get_req(uri)).await.unwrap();
        assert_eq!(r.headers()["location"], "/setup", "{uri}");
    }
    // First start: the browser's language, otherwise English.
    for (accept, lang) in [
        (Some("fr-CA,en;q=0.5"), "fr"),
        (Some("de-DE"), "de"),
        (Some("cs"), "cs"),
        (Some("pl-PL"), "pl"),
        (Some("pt-PT"), "en"),
        (Some(""), "en"),
        (None, "en"),
    ] {
        let mut req = Request::get("/setup").body(Body::empty()).unwrap();
        req.headers_mut().extend(accept.map(|a| (axum::http::header::ACCEPT_LANGUAGE, a.parse().unwrap())));
        let r = app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert!(body(r).await.contains(&format!(r#"<html lang="{lang}""#)), "{accept:?}");
    }
    // Step 2 is unreachable without a session, and a badly confirmed password creates nothing.
    let inst = "kind=sabnzbd&name=nas&base_url=https://sab.example&secret=k&enabled=on";
    app.clone().oneshot(form("/setup/instance", inst)).await.unwrap();
    assert!(st.store.list().unwrap().is_empty());
    let r = app.clone().oneshot(form("/setup", "username=bob&password=longsecret&confirm=othersecret")).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let r = app.clone().oneshot(form("/setup", "username=bob&password=&confirm=")).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "empty password");
    let r = app.clone().oneshot(form("/setup", "username=bob&password=ninechars&confirm=ninechars")).await.unwrap();
    assert!(body(r).await.contains("le mot de passe doit avoir au moins 10 caractères"));
    assert_eq!(st.store.count_users().unwrap(), 0);

    let r = app.clone().oneshot(form("/setup", "username=bob&password=longsecret&confirm=longsecret")).await.unwrap();
    assert_eq!(r.headers()["location"], "/setup/instance");
    let bob = cookie_of(&r);

    // The wizard is closed: no more anonymous creation, and step 2 requires login.
    let r = app.clone().oneshot(form("/setup", "username=eve&password=longsecret&confirm=longsecret")).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert_eq!(st.store.count_users().unwrap(), 1);
    let r = app.clone().oneshot(form("/setup/instance", inst)).await.unwrap();
    assert_eq!(r.headers()["location"], "/login");

    // Step 2: one can skip, or add the instance with the new account's session.
    assert_eq!(send(&app, get_req("/"), &bob).await.status(), StatusCode::OK);
    let page = body(send(&app, get_req("/setup/instance"), &bob).await).await;
    assert!(page.contains("Passer"));
    // Loaded twice, forms.js marks the form as sent then refuses to send it: "Add and finish" did nothing.
    assert_eq!(page.matches("/assets/forms.js").count(), 1, "forms.js must be loaded once");
    assert_eq!(send(&app, form("/setup/instance", inst), &bob).await.headers()["location"], "/");
    assert_eq!(st.store.list().unwrap().len(), 1);
    assert_eq!(send(&app, get_req("/setup/instance"), &bob).await.headers()["location"], "/");
}

#[tokio::test]
async fn simultaneous_setups_create_one_account() {
    let (app, st) = fresh_app();
    let go =
        |u: &str| app.clone().oneshot(form("/setup", &format!("username={u}&password=longsecret&confirm=longsecret")));
    let (a, b) = tokio::join!(go("bob"), go("eve"));
    let sessions = [a.unwrap(), b.unwrap()].iter().filter(|r| r.headers().contains_key("set-cookie")).count();
    assert_eq!((sessions, st.store.count_users().unwrap()), (1, 1));
}

#[tokio::test]
async fn setup_is_closed_when_the_environment_sets_an_account() {
    let (app, st) = app(false);
    assert_eq!(app.clone().oneshot(get_req("/")).await.unwrap().headers()["location"], "/login");
    let r = app.oneshot(form("/setup", "username=eve&password=longsecret&confirm=longsecret")).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert_eq!(st.store.count_users().unwrap(), 0);
}

#[tokio::test]
async fn local_users_lifecycle() {
    let (app, st) = app(false);
    // Without a session, no account can be created.
    let r = app.clone().oneshot(form("/users", "username=eve&password=longsecret")).await.unwrap();
    assert_eq!(r.headers()["location"], "/login");
    assert_eq!(st.store.count_users().unwrap(), 0);

    let admin = cookie_of(&app.clone().oneshot(form("/login", "username=admin&password=secret")).await.unwrap());
    let r = send(&app, form("/users", "username=alice&password="), &admin).await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    for name in ["alice", "bob"] {
        let r = send(&app, form("/users", &format!("username={name}&password=longsecret&role=admin")), &admin).await;
        assert_eq!((r.status(), body(r).await.as_str()), (StatusCode::OK, "Compte ajouté"));
    }
    let (a, b) = (st.store.list_users().unwrap()[0].id, st.store.list_users().unwrap()[1].id);
    let home = || Request::get("/").body(Body::empty()).unwrap();

    // The case of the username is ignored.
    let alice = cookie_of(&app.clone().oneshot(form("/login", "username=ALICE&password=longsecret")).await.unwrap());
    let bob = cookie_of(&app.clone().oneshot(form("/login", "username=bob&password=longsecret")).await.unwrap());
    assert_eq!(send(&app, home(), &alice).await.status(), StatusCode::OK);
    let page = body(send(&app, Request::get("/users").body(Body::empty()).unwrap(), &alice).await).await;
    assert!(page.contains("bob") && !page.contains("argon2"));

    // Alice cannot delete herself; changing her password keeps her session and closes the old one.
    assert_eq!(
        send(&app, form(&format!("/users/{a}/delete"), ""), &alice).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let r = send(&app, form(&format!("/users/{a}/password"), "password=newsecret1"), &alice).await;
    assert_eq!(send(&app, home(), &cookie_of(&r)).await.status(), StatusCode::OK);
    assert_eq!(send(&app, home(), &alice).await.headers()["location"], "/login");

    // Deleting an account closes its session and blocks its login.
    assert_eq!(send(&app, form(&format!("/users/{b}/delete"), ""), &admin).await.status(), StatusCode::OK);
    assert_eq!(send(&app, home(), &bob).await.headers()["location"], "/login");
    let r = app.clone().oneshot(form("/login", "username=bob&password=longsecret")).await.unwrap();
    assert!(r.headers().get("set-cookie").is_none());
}

#[tokio::test]
async fn a_local_account_changes_its_own_password() {
    let (app, st) = app(false);
    let log_in = async |user: &str, password: &str| {
        let r = app.clone().oneshot(form("/login", &format!("username={user}&password={password}"))).await.unwrap();
        r.headers().contains_key("set-cookie").then(|| cookie_of(&r))
    };
    st.store.create_user("alice", &auth::hash_password("longsecret").unwrap(), &Access::default()).unwrap();
    let (alice, elsewhere) =
        (log_in("alice", "longsecret").await.unwrap(), log_in("alice", "longsecret").await.unwrap());
    assert!(body(send(&app, get_req("/account"), &alice).await).await.contains("/account/password"));
    let change = async |current: &str, new: &str, confirm: &str| {
        let fields = format!("current={current}&password={new}&confirm={confirm}");
        send(&app, form("/account/password", &fields), &alice).await
    };
    let endless = "a".repeat(auth::PASSWORD_MAX + 1);
    for (current, new, confirm, why) in [
        ("wrongsecret", "newsecret1", "newsecret1", "le mot de passe actuel est incorrect"),
        ("longsecret", "newsecret1", "newsecret2", "les deux mots de passe sont différents"),
        ("longsecret", "short", "short", "au moins 10 caractères"),
        ("longsecret", &endless, &endless, "au plus 1024 caractères"),
        (&endless, "newsecret1", "newsecret1", "le mot de passe actuel est incorrect"),
    ] {
        let r = change(current, new, confirm).await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{why}");
        assert!(body(r).await.contains(why), "{why}");
    }
    assert!(log_in("alice", "newsecret1").await.is_none());
    assert!(log_in("alice", &endless).await.is_none() && log_in("nobody", &endless).await.is_none());

    // The other sessions end, this one goes on.
    let r = change("longsecret", "newsecret1", "newsecret1").await;
    assert_eq!(r.headers()["location"], "/account?saved=password");
    let page = body(send(&app, get_req("/account?saved=password"), &cookie_of(&r)).await).await;
    assert!(page.contains("Mot de passe changé"));
    assert_eq!(send(&app, get_req("/account"), &elsewhere).await.headers()["location"], "/login");
    assert!(log_in("alice", "longsecret").await.is_none() && log_in("alice", "newsecret1").await.is_some());

    // The password of the environment account is not in the database.
    let admin = log_in("admin", "secret").await.unwrap();
    assert!(!body(send(&app, get_req("/account"), &admin).await).await.contains("/account/password"));
    let r =
        send(&app, form("/account/password", "current=secret&password=newsecret1&confirm=newsecret1"), &admin).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn every_answer_carries_the_security_headers() {
    let (app, _) = app(false);
    for uri in ["/login", "/", "/healthz", "/assets/nav.js", "/missing"] {
        let r = app.clone().oneshot(get_req(uri)).await.unwrap();
        let is = |name: &str| r.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let csp = is("content-security-policy");
        assert!(csp.starts_with("default-src 'self';") && csp.contains("frame-ancestors 'none'"), "{uri}");
        assert!(!csp.contains("unsafe-eval") && !csp.contains("script-src"), "{uri}");
        assert_eq!((is("x-content-type-options"), is("referrer-policy")), ("nosniff", "same-origin"), "{uri}");
        // A page is kept by nobody; a static file has its own rule.
        let kept = if uri.starts_with("/assets/") { "no-cache" } else { "no-store" };
        assert_eq!(is("cache-control"), kept, "{uri}");
    }
}

/// The browser fetches the pages of the menu ahead of the click, from rules it only accepts under their own type.
#[tokio::test]
async fn the_menu_pages_are_fetched_ahead() {
    let (app, _) = app(false);
    let page = app.clone().oneshot(get_req("/login")).await.unwrap();
    assert_eq!(page.headers()["speculation-rules"], "\"/assets/prefetch.json\"");
    let rules = app.oneshot(get_req("/assets/prefetch.json")).await.unwrap();
    assert_eq!(rules.headers()["content-type"], "application/speculationrules+json");
    let rules: serde_json::Value = serde_json::from_str(&body(rules).await).unwrap();
    assert_eq!(rules["prefetch"][0]["where"]["selector_matches"], ".side-nav a");
}

/// Pages and scripts shrink to a quarter on the way; a client that does not ask gets them as they are.
#[tokio::test]
async fn answers_are_compressed_on_request() {
    let (app, _) = app(false);
    let ask = |uri: &str, gzip: bool| {
        let mut req = get_req(uri);
        if gzip {
            req.headers_mut().insert("accept-encoding", "gzip".parse().unwrap());
        }
        app.clone().oneshot(req)
    };
    let encoding = |r: &Response| r.headers().get("content-encoding").map(|v| v.to_str().unwrap().to_string());
    for uri in ["/login", "/assets/app.css"] {
        assert_eq!(encoding(&ask(uri, true).await.unwrap()).as_deref(), Some("gzip"), "{uri}");
        assert_eq!(encoding(&ask(uri, false).await.unwrap()), None, "{uri}");
    }
    // Fonts are compressed already.
    assert_eq!(encoding(&ask("/assets/fonts/inter-1.woff2", true).await.unwrap()), None);
}

/// Hashing the password takes a moment: the form says it was sent, from the script that marks it busy.
#[tokio::test]
async fn the_sign_in_form_can_say_it_was_sent() {
    let (app, _) = app(false);
    let page = body(app.oneshot(get_req("/login")).await.unwrap()).await;
    assert!(page.contains("/assets/forms.js"), "{page}");
    let (js, css) = (include_str!("../../../assets/forms.js"), include_str!("../../../assets/app.css"));
    assert!(js.contains(r#"closest(".login")"#) && css.contains(".login .form[aria-busy] .btn"));
}

/// A setting sent at once would reload the page under its own move: the script waits, the style sheet moves.
#[test]
fn a_setting_is_seen_changing_before_it_is_sent() {
    let (js, css) = (include_str!("../../../assets/forms.js"), include_str!("../../../assets/app.css"));
    assert!(
        js.contains(r#"closest?.("button.choice[aria-pressed]")"#)
            && js.contains("startViewTransition(pick).finished.finally(send)")
    );
    // The settings with nothing to show once saved are sent behind the page: no reload, no icon blinking.
    assert!(js.contains(r#"if (!("quiet" in form.dataset)) return form.requestSubmit(button);"#));
    let page = include_str!("../../../templates/settings.html");
    assert!(
        page.contains(r#"action="/settings/refresh" data-quiet"#)
            && page.contains(r#"action="/settings/updates" class="form" data-quiet"#)
            && page.contains(r#"action="/settings/reannounce" class="form" data-quiet"#)
    );
    assert!(css.contains(".modal[open] { opacity: 1; scale: 1; }") && css.contains("[open]::details-content"));
}

/// The Content-Security-Policy would silently refuse them.
#[test]
fn no_script_is_written_in_the_pages() {
    let inline = regex::Regex::new(
        r#"(?i)\s(on[a-z]+|hx-on[:\w-]*)\s*=|<script>|<script (?:[^s]|s[^r])|javascript:|hx-vals='?"?js:"#,
    )
    .unwrap();
    for file in std::fs::read_dir("templates").unwrap() {
        let path = file.unwrap().path();
        let html = std::fs::read_to_string(&path).unwrap();
        assert_eq!(inline.find(&html).map(|m| m.as_str()), None, "{}", path.display());
    }
}

#[tokio::test]
async fn metrics_are_columnar() {
    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=https://sab.example&secret=k&enabled=off"))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    let r =
        app.oneshot(Request::get(format!("/api/instances/{id}/metrics")).body(Body::empty()).unwrap()).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&body(r).await).unwrap();
    assert_eq!(v["epoch"], st.hub.epoch());
    assert!(v["ts"].as_array().unwrap().is_empty() && v["every"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn sso_flow_end_to_end() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
    use wiremock::matchers::{body_string_contains, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let idp = MockServer::start().await;
    let issuer = format!("{}/realms/master", idp.uri());
    Mock::given(path("/realms/master/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token"), "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"]
        })))
        .mount(&idp)
        .await;

    let mut cfg = Config::for_tests();
    cfg.oidc = Some(crate::config::OidcConfig {
        issuer: issuer.clone(),
        client_id: "oxydeck".into(),
        client_secret: "s3cret".into(),
        allowed_group: "Oxydeck".into(),
        ..Default::default()
    });
    let store = Store::in_memory(&cfg.secret_key).unwrap();
    let app = router(AppState::new(cfg, store, Hub::new(Duration::from_secs(3600))));

    // 1. /auth/login redirects to the provider with state, nonce and PKCE.
    let r = app.clone().oneshot(Request::get("/auth/login").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let loc = reqwest::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
    assert!(loc.as_str().starts_with(&format!("{issuer}/auth")));
    let q: std::collections::HashMap<_, _> = loc.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["redirect_uri"], "http://localhost:8080/auth/callback");
    assert!(q["scope"].contains("groups"));
    let flow = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();

    // 2. The provider returns a token for this code; the secret and the PKCE verifier are required.
    let claims = serde_json::json!({"iss": issuer, "aud": "oxydeck", "exp": 4_000_000_000i64, "nonce": q["nonce"],
                                    "sub": "42", "preferred_username": "bsmith", "name": "Bob Smith", "groups": ["Oxydeck"]});
    let id_token = format!("e30.{}.sig", B64.encode(claims.to_string()));
    Mock::given(path("/realms/master/token"))
        .and(body_string_contains("code=abc"))
        .and(body_string_contains("client_secret=s3cret"))
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id_token": id_token})))
        .expect(1)
        .mount(&idp)
        .await;

    // Error text without a valid `state`: refused, and never displayed.
    let bad = Request::get("/auth/callback?error=x&error_description=PIEGE")
        .header("cookie", &flow)
        .body(Body::empty())
        .unwrap();
    let r = app.clone().oneshot(bad).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let page = body(r).await;
    assert!(!page.contains("PIEGE") && page.contains("action=\"/login\""), "the local form is still offered");

    // Wrong state: refused.
    let bad = Request::get("/auth/callback?code=abc&state=other").header("cookie", &flow).body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(bad).await.unwrap().status(), StatusCode::BAD_REQUEST);

    // 3. Return from the provider: session opened.
    let cb = Request::get(format!("/auth/callback?code=abc&state={}", q["state"]))
        .header("cookie", &flow)
        .body(Body::empty())
        .unwrap();
    let r = app.clone().oneshot(cb).await.unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER, "{}", body(r).await);
    let session = r
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string())
        .find(|c| c.starts_with("oxydeck_session="))
        .expect("session cookie");
    let page = body(
        app.oneshot(Request::get("/account").header("cookie", session).body(Body::empty()).unwrap()).await.unwrap(),
    )
    .await;
    assert!(page.contains("Bob Smith") && page.contains("bsmith") && !page.contains("/account/name"));
}

/// Fake provider: publishes its configuration, and only recognises the secret "s3cret".
async fn fake_idp() -> (wiremock::MockServer, String) {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let idp = MockServer::start().await;
    let issuer = format!("{}/realms/master", idp.uri());
    let discovery = serde_json::json!({"issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token")});
    Mock::given(path("/realms/master/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(discovery))
        .mount(&idp)
        .await;
    let error = |code: u16, e: &str| ResponseTemplate::new(code).set_body_json(serde_json::json!({"error": e}));
    Mock::given(path("/realms/master/token"))
        .and(wiremock::matchers::basic_auth("oxydeck", "s3cret"))
        .respond_with(error(400, "invalid_grant"))
        .mount(&idp)
        .await;
    Mock::given(path("/realms/master/token"))
        .respond_with(error(401, "invalid_client"))
        .with_priority(10)
        .mount(&idp)
        .await;
    (idp, issuer)
}

/// Scopes are typed; the groups claim is a list from the issuer, which keeps a saved value it doesn't list,
/// and falls back to free text when it gives no list or can't be reached. The test warns of unlisted scopes.
#[tokio::test]
async fn oidc_lists_come_from_the_issuer() {
    use wiremock::matchers::{body_string_contains, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let idp = MockServer::start().await;
    let issuer = format!("{}/realms/lists", idp.uri());
    let discovery = serde_json::json!({"issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token"), "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
        "scopes_supported": ["openid", "profile", "email", "roles"], "claims_supported": ["sub", "roles", "groups"]});
    Mock::given(path("/realms/lists/.well-known/openid-configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(discovery))
        .mount(&idp)
        .await;
    let grant = ResponseTemplate::new(400).set_body_json(serde_json::json!({"error": "invalid_grant"}));
    Mock::given(path("/realms/lists/token"))
        .and(body_string_contains("client_secret=s3cret"))
        .respond_with(grant)
        .mount(&idp)
        .await;
    let (app, st) = app(true);
    let lists = |fields: String| {
        let app = app.clone();
        async move {
            let r = app.oneshot(form("/settings/oidc/lists", &fields)).await.unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            body(r).await
        }
    };

    let page = lists(format!("issuer={issuer}&scopes=openid+offline_access&groups_claim=")).await;
    for want in ["<option selected>groups</option>", r#"<option value="">Autre…</option>"#] {
        assert!(page.contains(want), "{want} missing from {page}");
    }
    assert!(!page.contains("Liste non fournie") && !page.contains("checkbox") && !page.contains(r#"name="scopes""#));
    // A saved claim the issuer doesn't list stays chosen.
    assert!(
        lists(format!("issuer={issuer}&groups_claim=member_of")).await.contains("<option selected>member_of</option>")
    );

    // Scopes as typed, `openid` first even if left out; the default set is saved empty.
    let save = |extra: &str| app.clone().oneshot(form("/settings/oidc", &(oidc_form(&issuer, "s3cret") + extra)));
    assert_eq!(save("&scopes=profile+groups&groups_claim=groups").await.unwrap().status(), StatusCode::SEE_OTHER);
    let cfg = settings::active_oidc(&st).unwrap();
    assert_eq!((cfg.scopes.as_str(), cfg.groups_claim.as_str()), ("", ""));
    let other = "&scopes=email++offline_access+email&groups_claim=&groups_claim_other=roles";
    assert_eq!(save(other).await.unwrap().status(), StatusCode::SEE_OTHER);
    let cfg = settings::active_oidc(&st).unwrap();
    assert_eq!((cfg.scopes.as_str(), cfg.groups_claim()), ("openid email offline_access", "roles"));
    let settings = body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await;
    assert!(settings.contains(r#"name="scopes" id="oidc-scopes" value="openid email offline_access""#));

    // The test passes either way, and names what the issuer doesn't list.
    let test = |scopes: &str| {
        let fields = oidc_form(&issuer, "s3cret") + "&scopes=" + scopes;
        let app = app.clone();
        async move { body(app.oneshot(form("/settings/oidc/test", &fields)).await.unwrap()).await }
    };
    let warned = test("email+offline_access").await;
    assert!(
        warned.contains("Scopes que le fournisseur ne liste pas") && warned.contains(": offline_access<"),
        "{warned}"
    );
    assert!(!test("profile+email").await.contains("ne liste pas"));

    // No list from the issuer, or no issuer at all: free text, with a short note only if the issuer was asked.
    let (_plain, plain) = fake_idp().await;
    for (issuer, note) in [(plain, true), ("http://127.0.0.1:9".to_string(), true), (String::new(), false)] {
        let page = lists(format!("issuer={issuer}&groups_claim=roles")).await;
        assert!(page.contains(r#"id="oidc-claim" value="roles""#), "{issuer}: {page}");
        assert_eq!(page.contains("Liste non fournie par le fournisseur"), note, "{issuer}");
    }
}

fn oidc_form(issuer: &str, secret: &str) -> String {
    format!("enabled=on&issuer={issuer}&client_id=oxydeck&client_secret={secret}&allowed_group=Oxydeck")
}

/// The current item of the account menu keeps its icon on the left, like the others: only a check after a label
/// goes to the right.
#[tokio::test]
async fn the_current_menu_item_keeps_its_icon_on_the_left() {
    let (app, _) = app(true);
    let page = body(app.oneshot(get_req("/account")).await.unwrap()).await;
    assert!(page.contains(r#"<a class="account-item" href="/account" aria-current="page"><svg class="i" "#), "{page}");
    let css = std::fs::read_to_string("assets/app.css").unwrap();
    for rule in css.lines().filter(|l| l.contains("margin-left: auto")) {
        assert!(!rule.contains("[aria-current]"), "{rule}");
    }
}

/// The GitHub logo needs a repository; sign-out needs an account.
#[tokio::test]
async fn the_menu_ends_with_language_github_and_sign_out() {
    async fn foot(st: AppState, cookie: &str) -> String {
        let page = body(send(&router(st), get_req("/"), cookie).await).await;
        // Once, at the bottom of the side menu: on small screens it opens as a drawer.
        assert!(page.contains(r#"id="lang-side""#) && page.matches("/account/lang").count() == 1);
        page.rsplit(r#"class="side-foot""#).next().unwrap().split("</aside>").next().unwrap().to_string()
    }
    let (_, open) = app(true);
    let bare = foot(AppState { repository: String::new(), ..open.clone() }, "").await;
    assert!(bare.contains(crate::VERSION) && bare.contains("© 2026 L0rd.be") && bare.contains("Made with"));
    assert!(!bare.contains("brand-github") && !bare.contains("/logout"));

    let (app, mut st) = app(false);
    let admin = cookie_of(&app.clone().oneshot(form("/login", "username=admin&password=secret")).await.unwrap());
    st.repository = "https://github.com/exemple/oxydeck".into();
    let full = foot(st, &admin).await;
    assert!(full.contains(r#"<a class="icon-btn" href="https://github.com/exemple/oxydeck" target="_blank" rel="noopener noreferrer" aria-label="GitHub""#));
    assert!(
        full.contains(r#"<form method="post" action="/logout">"#)
            && full.contains(r#"value="auto" aria-current="true""#)
    );
    let order = ["lang-side", "brand-github", "/logout"].map(|s| full.find(s).unwrap());
    assert!(order.is_sorted());
}

#[tokio::test]
async fn an_oxydeck_update_is_shown_until_hidden_by_each_account() {
    const REPO: &str = "exemple/oxydeck";
    let (_, mut st) = app(false);
    for name in ["alice", "bob"] {
        st.store.create_user(name, &auth::hash_password("x").unwrap(), &Access::admin()).unwrap();
    }
    let note = async |st: &AppState, cookie: &str| {
        let page = body(send(&router(st.clone()), get_req("/"), cookie).await).await;
        page.split(r#"class="update-note""#).nth(1).map(|s| s.split("side-foot").next().unwrap().to_string())
    };
    let mut cookies = vec![];
    for name in ["alice", "bob"] {
        cookies.push(cookie_of(
            &router(st.clone()).oneshot(form("/login", &format!("username={name}&password=x"))).await.unwrap(),
        ));
    }
    let (alice, bob) = (&cookies[0], &cookies[1]);

    // Without a repository, nothing, even if a version is known.
    st.releases.set(REPO, "900.0.0");
    st.repository = String::new();
    assert!(note(&st, alice).await.is_none());
    st.repository = format!("https://github.com/{REPO}");
    for old in ["0.0.1", crate::releases::installed(), "nightly"] {
        st.releases.set(REPO, old);
        assert!(note(&st, alice).await.is_none(), "{old}");
    }

    st.releases.set(REPO, "900.0.0");
    let shown = note(&st, alice).await.unwrap();
    assert!(shown.contains("900.0.0") && shown.contains("Mise à jour disponible") && !shown.contains("simulation"));
    assert!(shown.contains(
        r#"href="https://github.com/exemple/oxydeck/releases/tag/900.0.0" target="_blank" rel="noopener noreferrer""#
    ));

    // Hidden for Alice only, and for this version only.
    let hide =
        async |v: &str| send(&router(st.clone()), form("/account/update", &format!("hide={v}")), alice).await.status();
    assert_eq!(hide("1.2.3%22%3E").await, StatusCode::OK);
    assert!(note(&st, alice).await.is_some(), "unknown value: no effect");
    assert_eq!(hide("900.0.0").await, StatusCode::OK);
    assert!(note(&st, alice).await.is_none() && note(&st, bob).await.is_some());
    st.releases.set(REPO, "900.0.1");
    assert!(note(&st, alice).await.unwrap().contains("900.0.1"));

    // Demo: the made-up version says so, and needs no repository.
    let mut cfg = Config::for_tests();
    (cfg.auth_none, cfg.demo_release) = (true, Some("9.9.9".into()));
    let demo = AppState { cfg: Arc::new(cfg), repository: String::new(), ..st };
    assert!(note(&demo, "").await.unwrap().contains("9.9.9 (simulation)"));
}

/// Probes answer without sign-in, before setup too, and say nothing else.
#[tokio::test]
async fn the_health_probe_needs_no_login() {
    let (app, st) = app(false);
    let mut cfg = st.cfg.as_ref().clone();
    (cfg.admin_user, cfg.admin_password_hash) = (None, None);
    let fresh = AppState::new(cfg, Store::in_memory(&st.cfg.secret_key).unwrap(), Hub::new(Duration::from_secs(3600)));
    assert!(setup::needed(&fresh));
    for app in [app, router(fresh)] {
        let r = app.oneshot(get_req("/healthz")).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(body(r).await, "ok");
    }
}

#[tokio::test]
async fn stuck_torrents_are_left_alone_unless_asked() {
    let (app, st) = app(true);
    for (fields, on) in [("", false), ("reannounce=on", true), ("", false)] {
        app.clone().oneshot(form("/settings/reannounce", fields)).await.unwrap();
        let page = body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await;
        let (_, after) = page.split_once(r#"name="reannounce""#).unwrap();
        assert_eq!(after.split('>').next().unwrap().contains("checked"), on);
        assert_eq!(crate::options::saved(&st.store, st.cfg.poll).reannounce, on);
    }
}

#[tokio::test]
async fn settings_need_login() {
    let (app, st) = app(false);
    for uri in [
        "/account/units",
        "/settings/refresh",
        "/settings/updates",
        "/settings/reannounce",
        "/settings/disk",
        "/settings/webhook",
        "/settings/webhook/test",
        "/settings/indexers",
        "/settings/indexers/test",
        "/settings/indexers/1",
        "/settings/indexers/1/delete",
        "/settings/oidc",
        "/settings/oidc/test",
        "/settings/oidc/reset",
        "/account/look",
        "/account/lang",
        "/account/name",
        "/account/update",
    ] {
        let r = app.clone().oneshot(form(uri, "hide=1&units=binary&refresh=2&warning=20&critical=10&theme=light&accent=blue&lang=fr&name=x&issuer=&client_id=&client_secret=&allowed_group=")).await.unwrap();
        assert_eq!(r.headers()["location"], "/login", "{uri}");
    }
    assert_eq!(app.clone().oneshot(get_req("/settings")).await.unwrap().headers()["location"], "/login");
    assert_eq!(app.clone().oneshot(get_req("/account")).await.unwrap().headers()["location"], "/login");
    for key in ["prefs:open", "units", "refresh", "updates", "disk"] {
        assert!(st.store.setting(key).unwrap().is_none(), "{key}");
    }
}

/// The webhook is tested, then saved, and its headers never come back in a page.
#[tokio::test]
async fn webhook_settings_are_checked_then_saved() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers};
    let (app, st) = app(true);
    let srv = MockServer::start().await;
    let answer = ResponseTemplate::new(204);
    Mock::given(matchers::header("x-key", "s3cret")).respond_with(answer).expect(2).mount(&srv).await;
    let send = async |uri: &str, url: &str, more: &str| {
        let fields = format!("url={url}&method=POST&body=%7Btitle%7D&completed=on{more}");
        app.clone().oneshot(form(uri, &fields)).await.unwrap()
    };
    let url = srv.uri();
    let sent = body(send("/settings/webhook/test", &url, "&headers=X-Key:s3cret").await).await;
    assert!(sent.contains("HTTP 204") && st.store.setting("webhook").unwrap().is_none(), "{sent}");

    let bad = send("/settings/webhook", "nowhere", "&enabled=on&headers=X-Key:s3cret").await;
    assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body(bad).await;
    assert!(page.contains("Rien n") && page.contains("nowhere") && !page.contains("s3cret"));

    let r = send("/settings/webhook", &url, "&enabled=on&headers=X-Key:s3cret").await;
    assert_eq!(r.headers()["location"], "/settings?saved=webhook#webhook");
    let saved = || crate::webhook::Webhook::saved(&st.store).unwrap().unwrap();
    assert!(saved().enabled && saved().completed && !saved().disk && saved().lang == "fr");
    let page = body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await;
    assert!(page.contains(&url) && page.contains("Inchangé si vide") && !page.contains("s3cret"));

    // Left empty, the headers are those saved, but never for another server.
    assert!(body(send("/settings/webhook/test", &url, "").await).await.contains("HTTP 204"));
    let other = body(send("/settings/webhook/test", "http://127.0.0.1:9", "").await).await;
    assert!(other.contains("à nouveau les en-têtes"), "{other}");
    // Turned off, whatever is typed.
    assert_eq!(send("/settings/webhook", "nowhere", "").await.status(), StatusCode::SEE_OTHER);
    assert!(!saved().enabled && saved().url == url && saved().headers.contains("s3cret"));
}

/// A single value for polling, open pages and graphs.
#[tokio::test]
async fn the_refresh_period_drives_everything() {
    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on"))
        .await
        .unwrap();
    let instance = format!("/instances/{}", st.store.list().unwrap()[0].id);
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    let shown = async |secs: u64| {
        for uri in ["/", &instance] {
            let page = html(uri).await;
            let periods: Vec<_> =
                page.split(r#"hx-trigger="every "#).skip(1).map(|s| s.split('"').next().unwrap()).collect();
            assert!(!periods.is_empty() && periods.iter().all(|p| *p == format!("{secs}s")), "{uri} : {periods:?}");
            assert!(page.contains(&format!(r#"data-refresh="{secs}""#)));
        }
        html("/settings").await.contains(&format!(r#"value="{secs}" aria-pressed="true""#))
    };
    assert!(shown(5).await, "five seconds at start");
    for secs in [2, 10, 30, 5] {
        let r = app.clone().oneshot(form("/settings/refresh", &format!("refresh={secs}"))).await.unwrap();
        assert_eq!(r.headers()["location"], "/settings");
        assert!(shown(secs).await && st.hub.poll() == Duration::from_secs(secs));
    }
    for wrong in ["0", "1", "3", "-5", "", "abc"] {
        let r = app.clone().oneshot(form("/settings/refresh", &format!("refresh={wrong}"))).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{wrong}");
    }
    assert!(shown(5).await && st.hub.poll() == Duration::from_secs(5));
}

#[tokio::test]
async fn without_update_checks_nothing_is_announced() {
    let (_, mut st) = app(true);
    st.repository = "https://github.com/exemple/oxydeck".into();
    let app = router(st.clone());
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on"))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    st.releases.set("exemple/oxydeck", "900.0.0");
    st.releases.set("sabnzbd/sabnzbd", "5.2.0");
    let marks = async |installed: &str| {
        st.hub.record(id, Ok(crate::clients::Status { version: installed.into(), ..Default::default() }));
        let mut page = String::new();
        for uri in ["/".to_string(), format!("/instances/{id}")] {
            page += &body(app.clone().oneshot(get_req(&uri)).await.unwrap()).await;
        }
        assert!(page.contains(installed), "the installed version is still shown");
        [r#"class="update-note""#, "badge update", r#"aria-label="À jour""#].map(|m| page.contains(m))
    };
    let switch = async |fields: &str| {
        app.clone().oneshot(form("/settings/updates", fields)).await.unwrap().headers()["location"] == "/settings"
    };

    assert_eq!(marks("5.1.3").await, [true, true, false]);
    assert!(switch("").await);
    assert_eq!(marks("5.1.3").await, [false; 3], "even if a version is already known");
    assert_eq!(marks("5.2.0").await, [false; 3]);
    assert!(switch("updates=on").await);
    assert_eq!(marks("5.2.0").await, [true, false, true]);
}

/// A dialog that deletes says so before it is read: a warning sign in its title, as red as its button.
#[test]
fn a_dialog_that_deletes_wears_a_warning_sign() {
    for page in [
        include_str!("../../../templates/delete_dialog.html"),
        include_str!("../../../templates/clear_dialog.html"),
        include_str!("../../../templates/instances.html"),
        include_str!("../../../templates/users.html"),
    ] {
        let title = page.split("<h2").find(|h| h.contains("Delete a") || h.contains("Clear queue")).unwrap();
        assert!(title.contains(r#"class="danger""#) && title.contains(r#"icon("alert-triangle")"#), "{title}");
        assert!(title.contains(r#"<p class="danger-note">{{ t!("This can't be undone") }}</p>"#), "{title}");
    }
    assert!(include_str!("../../../assets/app.css").contains(".modal .btn.danger { background: var(--red);"));
}

/// Beside its name, an instance wears the logo of the software it runs; each logo ships with its licence.
#[tokio::test]
async fn an_instance_wears_the_logo_of_its_software() {
    let (app, st) = app(true);
    for kind in ["sabnzbd", "qbittorrent"] {
        let new = format!("kind={kind}&name={kind}-1&base_url=http://127.0.0.1:9&secret=k&username=u&enabled=on");
        app.clone().oneshot(form("/instances", &new)).await.unwrap();
        let id = st.store.list().unwrap().iter().find(|i| i.name == format!("{kind}-1")).unwrap().id;
        let page = body(app.clone().oneshot(get_req(&format!("/instances/{id}"))).await.unwrap()).await;
        assert!(page.contains(&format!(r#"<img class="kind-logo" src="/assets/logos/{kind}.svg"#)), "{kind}");
        for file in [format!("/assets/logos/{kind}.svg"), format!("/assets/LICENSE-{kind}-logo.txt")] {
            assert_eq!(app.clone().oneshot(get_req(&file)).await.unwrap().status(), StatusCode::OK, "{file}");
        }
    }
}

/// The main colour is chosen with the other preferences, not from the account menu of every page.
#[tokio::test]
async fn the_main_colour_is_chosen_in_the_preferences() {
    let (app, _st) = app(true);
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    let account = html("/account").await;
    assert!(account.contains("data-colours") && account.contains(r#"popovertarget="colour-panel""#));
    assert!(account.find("theme-title").unwrap() < account.find("data-colours").unwrap(), "under the theme");
    assert!(!html("/").await.contains("colour-panel"));
}

#[tokio::test]
async fn disk_thresholds_are_checked_and_shown() {
    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on"))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    let level = async |free, disk| {
        st.hub
            .record(id, Ok(crate::clients::Status { free_bytes: Some(free), disk_bytes: disk, ..Default::default() }));
        let (home, page) = (html("/").await, html(&format!("/instances/{id}")).await);
        let found = ["warning", "critical"].into_iter().find(|l| page.contains(&format!(r#"class="panel disk {l}""#)));
        for (l, text) in [("warning", "Espace disque faible"), ("critical", "Disque presque plein")] {
            assert_eq!(
                (home.contains(text), page.contains(text)),
                (found == Some(l), found == Some(l)),
                "the text goes with the colour"
            );
        }
        // On the dashboard the sign stands alone beside the name; its text is for the pointer and the screen reader.
        assert_eq!(home.contains(r#"class="why disk-sign "#), found.is_some());
        assert!(!home.contains("sub disk-alert"));
        found.unwrap_or("")
    };
    assert_eq!(level(15, Some(100)).await, "warning");
    assert_eq!(level(1, None).await, "", "unknown size");

    let save = async |warning: &str, critical: &str| {
        app.clone().oneshot(form("/settings/disk", &format!("warning={warning}&critical={critical}"))).await.unwrap()
    };
    for (warning, critical) in [("5", "5"), ("10", "20"), ("100", "5"), ("15", "0"), ("", ""), ("a", "5")] {
        let r = save(warning, critical).await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{warning} / {critical}");
        let page = body(r).await;
        assert!(
            page.contains(r#"role="alert""#)
                && page.contains(&format!(r#"name="warning" type="number" value="{warning}""#)),
            "input kept"
        );
    }
    assert_eq!(level(15, Some(100)).await, "warning", "nothing changed");
    assert_eq!(save("20", "15").await.headers()["location"], "/settings?saved=disk#disk");
    assert_eq!(level(15, Some(100)).await, "critical");
    save("14", "5").await;
    assert_eq!(level(15, Some(100)).await, "");
    let page = html("/settings?saved=disk").await;
    assert!(page.contains(r#"name="warning" type="number" value="14""#));
    // The bar under the two fields is drawn by the script from what they hold: nothing typed goes into a style.
    assert!(page.contains(r#"<div class="zones" aria-hidden="true">"#) && !page.contains("--warning"), "{page}");
    assert!(include_str!("../../../assets/forms.js").contains(r#"querySelectorAll(".zones")"#));
}

#[tokio::test]
async fn units_apply_to_every_page_and_to_limits() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::body_string_contains};
    const GIB: u64 = 1 << 30;
    let (app, st) = app(true);
    let sab = MockServer::start().await;
    let answer = serde_json::json!({
        "status": true, "queue": {"kbpersec": "43315.20", "diskspace1": "50", "mbleft": "1024", "noofslots_total": 1,
            "slots": [{"filename": "a", "mb": "2048", "mbleft": "1024", "percentage": "50"}]},
        "history": {"noofslots": 1, "slots": [{"name": "b", "bytes": 3 * GIB, "completed": 1, "status": "Completed"}]},
    });
    Mock::given(body_string_contains("apikey=k"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(&sab)
        .await;
    let f = format!("kind=sabnzbd&name=nas&base_url={}&secret=k&enabled=on", sab.uri());
    app.clone().oneshot(form("/instances", &f)).await.unwrap();
    let id = st.store.list().unwrap()[0].id;
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;

    // By default nothing changes: Mo and Go, base 1024.
    for (choice, speed, free, done, size, unit, sent) in [
        ("", "42,3 Mo/s", "50,0 Go", "1,00 Go <span class=\"muted\">/ 2,00 Go", "3,00 Go", "Mo/s", "12800K"),
        (
            "binary",
            "42,3 MiB/s",
            "50,0 GiB",
            "1,00 GiB <span class=\"muted\">/ 2,00 GiB",
            "3,00 GiB",
            "MiB/s",
            "12800K",
        ),
        (
            "decimal",
            "44,4 MB/s",
            "53,7 GB",
            "1,07 GB <span class=\"muted\">/ 2,15 GB",
            "3,22 GB",
            "MB/s",
            "12207.0312K",
        ),
        ("usual", "42,3 Mo/s", "50,0 Go", "1,00 Go <span class=\"muted\">/ 2,00 Go", "3,00 Go", "Mo/s", "12800K"),
    ] {
        if !choice.is_empty() {
            let r = app.clone().oneshot(form("/account/units", &format!("units={choice}"))).await.unwrap();
            assert_eq!(r.headers()["location"], "/account");
        }
        // The fragment rendered by the action, then every page.
        let part =
            body(app.clone().oneshot(form(&format!("/instances/{id}/limit"), "custom=12,5")).await.unwrap()).await;
        assert!(part.contains(speed) && part.contains(free), "{choice} : {part}");
        let last =
            sab.received_requests().await.unwrap().into_iter().rfind(|r| sent_by(r).contains("speedlimit")).unwrap();
        assert!(sent_by(&last).ends_with(&format!("value={sent}")), "{choice} : {}", sent_by(&last));
        let dash = html("/").await;
        assert!(dash.contains(speed) && dash.contains(free), "{choice}");
        let page = html(&format!("/instances/{id}")).await;
        assert!(page.contains(done) && page.contains(&format!("10 {unit}</button>")), "{choice}");
        assert!(html(&format!("/fragments/stats/{id}")).await.contains(speed), "{choice}");
        assert!(html(&format!("/instances/{id}/history")).await.contains(size), "{choice}");
        // Graphs reuse the unit set on the page.
        let symbols = if choice == "decimal" {
            r#"data-units="B kB MB GB TB PB" data-base="1000""#
        } else {
            r#"data-base="1024""#
        };
        assert!(dash.contains(symbols), "{choice}");
        let pressed = if choice.is_empty() { "usual" } else { choice };
        assert!(html("/account").await.contains(&format!(r#"value="{pressed}" aria-pressed="true""#)), "{choice}");
    }
    let bad = app.clone().oneshot(form(&format!("/instances/{id}/limit"), "custom=vite")).await.unwrap();
    assert!(body(bad).await.contains("n&#39;est pas une vitesse en Mo/s"));
    assert_eq!(
        app.oneshot(form("/account/units", "units=pouces")).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn oidc_settings_are_checked_then_saved() {
    let (idp, issuer) = fake_idp().await;
    let (app, st) = app(true);
    let save = |b: String| app.clone().oneshot(form("/settings/oidc", &b));
    let has_sso =
        || async { body(app.clone().oneshot(get_req("/login")).await.unwrap()).await.contains("/auth/login") };

    // Unreachable issuer, refused secret, missing fields: nothing is saved, and the input comes back without the secret.
    for bad in [
        oidc_form("http://127.0.0.1:9", "s3cret"),
        oidc_form(&issuer, "FAUX"),
        oidc_form(&issuer, ""),
        oidc_form("http://sso.example.org", "s3cret"),
    ] {
        let r = save(bad).await.unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let page = body(r).await;
        assert!(page.contains("Rien n") && !page.contains("s3cret") && !page.contains("FAUX"));
    }
    assert!(st.store.setting("oidc").unwrap().is_none() && !has_sso().await);

    assert_eq!(save(oidc_form(&issuer, "s3cret")).await.unwrap().status(), StatusCode::SEE_OTHER);
    assert!(has_sso().await);
    let page = body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await;
    assert!(page.contains(&issuer) && page.contains("Inchangé si vide") && !page.contains("s3cret"));

    // Secret left empty: kept. But never sent to another issuer.
    assert_eq!(save(oidc_form(&issuer, "")).await.unwrap().status(), StatusCode::SEE_OTHER);
    assert_eq!(settings::active_oidc(&st).unwrap().client_secret, "s3cret");
    let (other, other_issuer) = fake_idp().await;
    for uri in ["/settings/oidc", "/settings/oidc/test"] {
        let page = body(app.clone().oneshot(form(uri, &oidc_form(&other_issuer, ""))).await.unwrap()).await;
        assert!(page.contains("secret à saisir de nouveau"), "{uri}");
    }
    assert!(other.received_requests().await.unwrap().is_empty());

    // Turning SSO off works even if the provider is down, and keeps the configuration.
    drop(idp);
    let off = oidc_form(&issuer, "").replace("enabled=on&", "");
    assert_eq!(save(off).await.unwrap().status(), StatusCode::SEE_OTHER);
    assert!(!has_sso().await);
    assert_eq!(app.clone().oneshot(get_req("/auth/login")).await.unwrap().status(), StatusCode::NOT_FOUND);
    assert!(body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await.contains(&issuer));
}

/// A provider that moves its endpoints under the same address needs no restart: a test or a save reads them again,
/// and so does the passing of time.
#[tokio::test]
async fn oidc_follows_a_provider_that_moves_its_endpoints() {
    use wiremock::matchers::path;
    use wiremock::{Mock, ResponseTemplate};
    let (idp, issuer) = fake_idp().await;
    let (app, st) = app(true);
    let send = |uri| app.clone().oneshot(form(uri, &oidc_form(&issuer, "s3cret")));
    let sign_in = || async {
        let r = app.clone().oneshot(get_req("/auth/login")).await.unwrap();
        r.headers()["location"].to_str().unwrap().split('?').next().unwrap().to_string()
    };
    let moved = async |to: &str| {
        let at = format!("{issuer}/{to}");
        let d = serde_json::json!({"issuer": issuer, "authorization_endpoint": at, "token_endpoint": format!("{issuer}/token")});
        Mock::given(path("/realms/master/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(d))
            .with_priority(if to == "second" { 2 } else { 1 })
            .mount(&idp)
            .await;
        at
    };
    assert_eq!(send("/settings/oidc").await.unwrap().status(), StatusCode::SEE_OTHER);
    let first = format!("{issuer}/auth");
    assert_eq!(sign_in().await, first);

    let second = moved("second").await;
    assert_eq!(sign_in().await, first, "still in memory");
    assert_eq!(send("/settings/oidc/test").await.unwrap().status(), StatusCode::OK);
    assert_eq!(sign_in().await, second);

    let third = moved("third").await;
    st.oidc_discovery.lock().unwrap().as_mut().unwrap().2 = std::time::Instant::now();
    assert_eq!(sign_in().await, third);
}

#[tokio::test]
async fn oidc_works_with_another_provider() {
    let (_idp, issuer) = fake_idp().await;
    let (app, st) = app(true);
    let custom = oidc_form(&issuer, "s3cret") + "&name=Authentik&scopes=openid+email&groups_claim=roles";
    assert_eq!(app.clone().oneshot(form("/settings/oidc", &custom)).await.unwrap().status(), StatusCode::SEE_OTHER);
    assert!(body(app.clone().oneshot(get_req("/login")).await.unwrap()).await.contains("Authentik"));
    let r = app.clone().oneshot(get_req("/auth/login")).await.unwrap();
    assert!(r.headers()["location"].to_str().unwrap().contains("scope=openid+email&"));
    assert_eq!(settings::active_oidc(&st).unwrap().groups_claim(), "roles");

    // Without an allowed group nothing is saved: otherwise any account of the provider would get in.
    let open = oidc_form(&issuer, "").replace("allowed_group=Oxydeck", "allowed_group=");
    assert_eq!(
        app.clone().oneshot(form("/settings/oidc", &open)).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(settings::active_oidc(&st).unwrap().allowed_group, "Oxydeck");

    // Without a name of its own, the provider is not taken for Keycloak.
    let unnamed = format!(
        r#"{{"enabled":true,"issuer":"{issuer}","client_id":"oxydeck","client_secret":"s3cret","allowed_group":"Oxydeck","admin_group":"","name":"","scopes":"","groups_claim":""}}"#
    );
    st.store.set_setting("oidc", &unnamed).unwrap();
    let page = body(app.clone().oneshot(get_req("/login")).await.unwrap()).await;
    assert!(page.contains("OpenID Connect") && !page.contains("Keycloak"));
    assert!(!body(app.oneshot(get_req("/settings")).await.unwrap()).await.contains("Keycloak"));
}

#[tokio::test]
async fn saved_oidc_replaces_the_environment_until_reset() {
    let mut cfg = Config::for_tests();
    let env = crate::config::OidcConfig {
        issuer: "https://env".into(),
        client_id: "oxydeck".into(),
        client_secret: "ENVSECRET".into(),
        allowed_group: "Oxydeck".into(),
        ..Default::default()
    };
    (cfg.auth_none, cfg.oidc) = (true, Some(env));
    let store = Store::in_memory(&cfg.secret_key).unwrap();
    let st = AppState::new(cfg, store, Hub::new(Duration::from_secs(3600)));
    let app = router(st.clone());
    let (_idp, issuer) = fake_idp().await;
    let shown = body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await;
    assert!(shown.contains("https://env") && !shown.contains("ENVSECRET") && !shown.contains("/settings/oidc/reset"));

    app.clone().oneshot(form("/settings/oidc", &oidc_form(&issuer, "s3cret"))).await.unwrap();
    assert_eq!(settings::active_oidc(&st).unwrap().issuer, issuer);
    assert!(body(app.clone().oneshot(get_req("/settings")).await.unwrap()).await.contains("/settings/oidc/reset"));
    app.oneshot(form("/settings/oidc/reset", "")).await.unwrap();
    assert_eq!(settings::active_oidc(&st).unwrap().issuer, "https://env");
}

#[tokio::test]
async fn theme_belongs_to_each_account() {
    let (app, st) = app(false);
    for name in ["alice", "bob"] {
        st.store.create_user(name, &auth::hash_password("x").unwrap(), &Access::admin()).unwrap();
    }
    let login = async |name: &str| {
        cookie_of(&app.clone().oneshot(form("/login", &format!("username={name}&password=x"))).await.unwrap())
    };
    let (alice, bob) = (login("alice").await, login("bob").await);
    let shown = async |uri: &str, cookie: &str| {
        let page = body(send(&app, get_req(uri), cookie).await).await;
        page.split("data-theme=").nth(1).unwrap().split(" style=").next().unwrap().to_string()
    };

    assert_eq!(shown("/login", "a=b").await, r#""dark" data-accent="rust""#);
    assert_eq!(
        send(&app, form("/account/look", "theme=rose&accent=blue"), &alice).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(send(&app, form("/account/look", "theme=light&accent=violet"), &alice).await.status(), StatusCode::OK);
    assert_eq!(shown("/", &alice).await, r#""light" data-accent="violet""#);
    assert_eq!(shown("/", &bob).await, r#""dark" data-accent="rust""#);

    // A page made before a change says so: its script then knows that its theme is the old one.
    let page = body(send(&app, get_req("/"), &alice).await).await;
    let made: i64 = page.split_once(r#"data-at=""#).unwrap().1.split('"').next().unwrap().parse().unwrap();
    let saved = send(&app, form("/account/look", "theme=light"), &alice).await;
    assert!(saved.headers()["x-at"].to_str().unwrap().parse::<i64>().unwrap() >= made);

    // A preference changes only itself: neither the language nor the theme icon touches the others.
    send(&app, form("/account/lang", "lang=en"), &alice).await;
    send(&app, form("/account/look", "theme=dark"), &alice).await;
    assert_eq!(shown("/", &alice).await, r#""dark" data-accent="violet""#);
    send(&app, form("/account/look", "accent=blue"), &bob).await;
    assert_eq!(shown("/", &bob).await, r#""dark" data-accent="blue""#);

    // Free colour: on every page from the first render, and nothing but a colour gets in.
    for bad in ["%23ffee0", "custom", "red;--x:1", "%23ffee00%22%3E%3Cb%3E"] {
        assert_eq!(
            send(&app, form("/account/look", &format!("accent={bad}")), &alice).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }
    send(&app, form("/account/look", "accent=%23FFEE00"), &alice).await;
    for uri in ["/", "/instances", "/account"] {
        let page = body(send(&app, get_req(uri), &alice).await).await;
        assert!(page.contains(r##"data-theme="dark" data-accent="custom" style="--pick: #ffee00">"##), "{uri}");
        // The picker itself is on the page of the preferences only.
        assert!(
            page.contains(r##"<input value="#ffee00" maxlength="7""##) == (uri == "/account")
                && !page.contains("type=\"color\"")
                && !page.contains(r#"" checked><span class="swatch""#)
        );
    }
    // A corrupted preference in the database does not reach the page.
    st.store.set_setting(&account::local_key("bob"), r##"{"accent":"#fff\"><script>"}"##).unwrap();
    assert_eq!(shown("/", &bob).await, r#""dark" data-accent="rust""#);
}

#[tokio::test]
async fn local_accounts_choose_their_display_name() {
    let (app, st) = app(false);
    let admin = cookie_of(&app.clone().oneshot(form("/login", "username=admin&password=secret")).await.unwrap());
    let save = async |name: &str| send(&app, form("/account/name", &format!("name={name}")), &admin).await;
    let button = async || {
        let page = body(send(&app, get_req("/"), &admin).await).await;
        page.split(r#"class="account-who">"#)
            .nth(1)
            .unwrap()
            .split("<p>")
            .nth(1)
            .unwrap()
            .split('<')
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(button().await, "admin");
    assert_eq!(save("+Bob+Smith+").await.headers()["location"], "/account?saved=name");
    assert_eq!(button().await, "Bob Smith");
    assert_eq!(save("%3Cb%3E").await.status(), StatusCode::SEE_OTHER);
    assert_eq!(button().await, "&#60;b&#62;", "escaped");
    for bad in ["a".repeat(65), "a%0Ab".into()] {
        assert_eq!(save(&bad).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    // The login name does not change, and an empty name goes back to it.
    assert!(
        app.clone()
            .oneshot(form("/login", "username=admin&password=secret"))
            .await
            .unwrap()
            .headers()
            .contains_key("set-cookie")
    );
    save("").await;
    assert_eq!(button().await, "admin");
    assert_eq!(st.store.count_users().unwrap(), 0);
}

#[tokio::test]
async fn sso_preferences_follow_the_provider_identifier() {
    use axum_extra::extract::cookie::PrivateCookieJar;
    let (app, st) = app(false);
    let oidc = serde_json::json!({"enabled": true, "issuer": "https://sso", "client_id": "c", "client_secret": "s", "allowed_group": "g", "admin_group": "", "name": "", "scopes": "", "groups_claim": ""});
    st.store.set_setting("oidc", &oidc.to_string()).unwrap();
    let session = |id: &str, login: &str, name: &str| {
        let who = oidc::Identity { id: id.into(), login: login.into(), name: name.into(), admin_group: None };
        cookie_of(&auth::with_sso_session(PrivateCookieJar::new(st.key.clone()), &st, &who).unwrap().into_response())
    };
    let bob = session("id-1", "bsmith", "Bob|Smith");
    assert!(body(send(&app, get_req("/account"), &bob).await).await.contains("Bob|Smith"));
    // The name is fixed, even if the form is bypassed.
    let r = send(&app, form("/account/name", "name=Pirate"), &bob).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert!(!body(send(&app, get_req("/account"), &bob).await).await.contains("Pirate"));

    // Renamed at the provider: same preferences. Namesakes, SSO or local: separate preferences.
    send(&app, form("/account/look", "theme=light&accent=blue"), &bob).await;
    let light =
        async |cookie: &str| body(send(&app, get_req("/"), cookie).await).await.contains(r#"data-theme="light""#);
    assert!(light(&session("id-1", "bob", "Bob")).await);
    assert!(!light(&session("id-2", "bsmith", "Bob")).await);
    st.store.create_user("bsmith", &auth::hash_password("x").unwrap(), &Access::admin()).unwrap();
    let local = cookie_of(&app.clone().oneshot(form("/login", "username=bsmith&password=x")).await.unwrap());
    assert!(!light(&local).await);
    // A "|" in the identifier does not shift the fields.
    assert!(
        body(send(&app, get_req("/"), &session("id-3", "a|b", "Vrai nom")).await).await.contains("Compte de Vrai nom")
    );
}

#[tokio::test]
async fn without_accounts_preferences_are_shared() {
    let (app, _) = app(true);
    app.clone().oneshot(form("/account/look", "theme=light&accent=blue")).await.unwrap();
    let page = body(app.clone().oneshot(get_req("/account")).await.unwrap()).await;
    assert!(page.contains(r#"data-theme="light""#) && !page.contains("/logout") && !page.contains("/account/name"));
    assert_eq!(app.oneshot(form("/account/name", "name=x")).await.unwrap().status(), StatusCode::FORBIDDEN);
}

fn get_in(uri: &str, accept: &str) -> Request<Body> {
    Request::get(uri).header("accept-language", accept).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn language_follows_the_browser_until_the_user_chooses() {
    let (app, st) = app(false);
    let page = async |accept: &str, cookie: &str| body(send(&app, get_in("/login", accept), cookie).await).await;
    assert!(page("fr-BE,en;q=0.5", "a=b").await.contains("Se souvenir de moi"));
    for other in ["en-GB", "pt"] {
        let html = page(other, "a=b").await;
        assert!(html.contains("Remember me") && html.contains(r#"<html lang="en""#), "{other}");
    }

    for name in ["alice", "bob"] {
        st.store.create_user(name, &auth::hash_password("x").unwrap(), &Access::admin()).unwrap();
    }
    let login = async |name: &str| {
        cookie_of(&app.clone().oneshot(form("/login", &format!("username={name}&password=x"))).await.unwrap())
    };
    let (alice, bob) = (login("alice").await, login("bob").await);

    // Alice's choice follows her with an English browser, and changes nothing for Bob.
    let r = send(&app, form("/account/lang", "lang=fr"), &alice).await;
    assert_eq!(r.headers()["location"], "/");
    assert_eq!(cookie_of(&r), "oxydeck_lang=fr");
    // Back to the page the choice came from, and to no other address.
    for (from, to) in [
        ("http://localhost:8080/instances/3/history?q=a", "/instances"),
        ("http://localhost:8080/instances/3", "/instances/3"),
        ("http://localhost:8080/instances/3/edit", "/instances/3/edit"),
        // After a refused submission, the displayed address cannot be opened by a link.
        ("http://localhost:8080/instances/3/pause", "/instances"),
        ("http://localhost:8080/account/name", "/account"),
        ("http://localhost:8080/users/4/password", "/users"),
        ("http://localhost:8080//evil.example/x", "/"),
        ("http://localhost:8080//instances//3", "/instances/3"),
        ("https://evil.example/settings", "/settings"),
        ("not an address", "/"),
    ] {
        let mut req = form("/account/lang", "lang=fr");
        req.headers_mut().insert("referer", from.parse().unwrap());
        assert_eq!(send(&app, req, &alice).await.headers()["location"], to, "{from}");
    }
    assert!(body(send(&app, get_in("/settings", "en"), &alice).await).await.contains("Réglages"));
    assert!(body(send(&app, get_in("/settings", "en"), &bob).await).await.contains("Settings"));
    // Signed out, the login page keeps the language thanks to the cookie; a tampered cookie is ignored.
    assert!(page("en", "oxydeck_lang=fr").await.contains("Se souvenir de moi"));
    assert!(page("en", "oxydeck_lang=<b>").await.contains("Remember me"));

    assert_eq!(send(&app, form("/account/lang", "lang=xx"), &alice).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    send(&app, form("/account/lang", "lang=auto"), &alice).await;
    assert!(body(send(&app, get_in("/settings", "en"), &alice).await).await.contains("Settings"));

    // A deleted account does not leave its language to the next one with the same name.
    send(&app, form("/account/lang", "lang=fr"), &bob).await;
    assert!(st.store.setting(&account::local_key("bob")).unwrap().is_some());
    let id = st.store.list_users().unwrap().iter().find(|u| u.username == "bob").unwrap().id;
    send(&app, form(&format!("/users/{id}/delete"), ""), &alice).await;
    assert!(st.store.setting(&account::local_key("bob")).unwrap().is_none());
}

/// The form sent to a fake server.
fn sent_by(req: &wiremock::Request) -> &str {
    std::str::from_utf8(&req.body).unwrap()
}

/// Fake SABnzbd with `n` completed downloads, at seconds `first`, `first + 10`…
async fn fake_sab(prefix: &str, n: i64, first: i64) -> wiremock::MockServer {
    use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::body_string_contains};
    let server = MockServer::start().await;
    let all: Vec<_> = (0..n)
        .rev()
        .map(|i| serde_json::json!({"name": format!("{prefix}{i}"), "bytes": 1, "completed": first + i * 10, "status": "Completed"}))
        .collect();
    let answer = move |req: &Request| {
        let arg = |k: &str| {
            sent_by(req)
                .split('&')
                .find_map(|pair| pair.strip_prefix(k)?.strip_prefix('=')?.parse::<usize>().ok())
                .unwrap_or(0)
        };
        let slots: Vec<_> = all.iter().skip(arg("start")).take(arg("limit")).collect();
        ResponseTemplate::new(200)
            .set_body_json(serde_json::json!({"history": {"noofslots": all.len(), "slots": slots}}))
    };
    Mock::given(body_string_contains("mode=history")).respond_with(answer).mount(&server).await;
    server
}

/// The history has no page of its own: that of a SABnzbd instance asks for it, qBittorrent has its list of torrents.
#[tokio::test]
async fn the_history_is_in_the_page_of_its_instance() {
    let (app, _) = app(true);
    let sab = fake_sab("alpha-", 3, 1000).await;
    for (name, kind, url) in [
        ("nas", "sabnzbd", sab.uri()),
        ("seedbox", "qbittorrent", sab.uri()),
        ("offline", "sabnzbd", "http://127.0.0.1:9".into()),
    ] {
        let f = format!("kind={kind}&name={name}&base_url={url}&username=u&secret=k&enabled=on");
        assert_eq!(app.clone().oneshot(form("/instances", &f)).await.unwrap().status(), StatusCode::SEE_OTHER);
    }
    let get = async |uri: &str| app.clone().oneshot(get_req(uri)).await.unwrap();
    assert_eq!(get("/history").await.status(), StatusCode::NOT_FOUND);
    assert!(!body(get("/").await).await.contains("/history"));
    let page = body(get("/instances/1").await).await;
    assert!(page.contains(r#"hx-get="/instances/1/history" hx-trigger="load""#) && !page.contains("alpha-"));
    assert!(!body(get("/instances/2").await).await.contains("/history"));
    assert_eq!(get("/instances/2/history").await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // A list only, never a page in the page; one that does not answer says so and keeps trying.
    let list = body(get("/instances/1/history").await).await;
    assert!(list.contains("alpha-2") && !list.contains("<html") && list.contains(r#"hx-trigger="every"#));
    let down = body(get("/instances/3/history").await).await;
    assert!(down.contains("SABnzbd injoignable") && down.contains(r#"hx-trigger="every"#));
}

#[tokio::test]
async fn history_shows_ten_twenty_or_fifty_lines() {
    let (app, _) = app(true);
    let (full, empty) = (fake_sab("alpha-", 55, 1000).await, fake_sab("", 0, 0).await);
    for (name, url) in [("a", full.uri()), ("b", empty.uri())] {
        app.clone()
            .oneshot(form("/instances", &format!("kind=sabnzbd&name={name}&base_url={url}&secret=k&enabled=on")))
            .await
            .unwrap();
    }
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    let names = |page: &str| {
        page.split(r#"class="name" title=""#)
            .skip(1)
            .map(|s| s.split('"').next().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    for (per, sizes) in [(10, vec![10, 10, 10, 10, 10, 5]), (20, vec![20, 20, 15]), (50, vec![50, 5])] {
        let mut seen = vec![];
        for (i, size) in sizes.iter().enumerate() {
            let page = html(&format!("/instances/1/history?per={per}&page={}", i + 1)).await;
            let rows = names(&page);
            assert_eq!(rows.len(), *size, "{per}, page {}", i + 1);
            assert!(
                page.contains(&format!("Page {} sur {}", i + 1, sizes.len())) && page.contains("55 téléchargements")
            );
            seen.extend(rows);
        }
        assert_eq!(seen, (0..55).rev().map(|i| format!("alpha-{i}")).collect::<Vec<_>>(), "{per}");
        // Page too far: the last one, not an empty list.
        let late = html(&format!("/instances/1/history?per={per}&page=40")).await;
        assert!(
            names(&late).len() == *sizes.last().unwrap() && late.contains(&format!("Page {0} sur {0}", sizes.len()))
        );
    }
    for odd in ["", "?per=", "?per=30", "?per=0", "?per=-1", "?per=abc"] {
        assert_eq!(names(&html(&format!("/instances/1/history{odd}")).await).len(), 20, "{odd}");
    }
    // Its buttons and its refresh keep the size and the search, whatever is typed.
    let page = html("/instances/1/history?q=a%26b+%22c&per=10&page=1").await;
    let at = |n: u64| format!(r#"hx-get="/instances/1/history?q=a%26b+%22c&#38;per=10&#38;page={n}""#);
    assert!(page.contains(&at(1)) && page.contains(&at(2)), "{page}");
    assert!(html("/instances/2/history?q=rien&page=3").await.contains("Rien ne correspond"));

    // The choice is kept for later visits; an address carrying another size does not change it.
    let choose =
        async |fields: &str| body(app.clone().oneshot(form("/instances/1/history", fields)).await.unwrap()).await;
    let page = choose("per=50&q=alpha").await;
    assert!(names(&page).len() == 50 && page.contains("q=alpha"));
    assert_eq!(names(&html("/instances/1/history?per=10").await).len(), 10);
    assert_eq!(names(&html("/instances/1/history").await).len(), 50);
    assert!(html("/instances/1").await.contains("<option selected>50</option>"));
    assert_eq!(names(&choose("per=9999").await).len(), 50);
}

#[tokio::test]
async fn versions_point_to_a_newer_release_only() {
    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on"))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    let html = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    let installed =
        |version: &str| st.hub.record(id, Ok(crate::clients::Status { version: version.into(), ..Default::default() }));
    let link =
        r#"href="https://github.com/sabnzbd/sabnzbd/releases/tag/5.2.0" target="_blank" rel="noopener noreferrer""#;
    let pages = ["/".to_string(), format!("/instances/{id}"), format!("/fragments/stats/{id}")];

    // (installed, published, link to the new one, "up to date" tick). The dashboard only has the link.
    for (have, latest, update, fresh) in [
        ("5.1.3", None, false, false),
        ("5.1.3", Some("5.2.0"), true, false),
        ("5.2.0", Some("5.2.0"), false, true),
        ("5.3.0Beta1", Some("5.2.0"), false, true),
        ("develop", Some("5.2.0"), false, false),
        ("<b>1</b>", Some("5.2.0"), false, false),
        ("", Some("5.2.0"), false, false),
    ] {
        if let Some(latest) = latest {
            st.releases.set("sabnzbd/sabnzbd", latest);
        }
        installed(have);
        for uri in &pages {
            let page = html(uri).await;
            assert_eq!(
                (page.contains(link), page.contains(r#"aria-label="À jour""#)),
                (update, fresh && uri != "/"),
                "{have} {latest:?} {uri}"
            );
            assert!(!page.contains("<b>1</b>") && (uri == "/" || have.contains('<') || page.contains(have)));
        }
    }
}

#[tokio::test]
async fn the_queue_refreshes_itself_unless_the_instance_is_off() {
    let (app, st) = app(true);
    let fields = "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k";
    app.clone().oneshot(form("/instances", &format!("{fields}&enabled=on"))).await.unwrap();
    let uri = format!("/instances/{}", st.store.list().unwrap()[0].id);
    let html = async || body(app.clone().oneshot(get_req(&uri)).await.unwrap()).await;
    assert!(html().await.contains(&format!(r#"id="queue" hx-get="{uri}" hx-trigger="every 5s""#)));
    app.clone().oneshot(form(&uri, fields)).await.unwrap();
    assert!(!st.store.list().unwrap()[0].enabled);
    assert!(html().await.contains(r#"id="queue">"#));
}

#[tokio::test]
async fn queue_items_are_paused_and_prioritised_from_the_page() {
    use wiremock::matchers::{body_string_contains, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let srv = MockServer::start().await;
    let item = "SABnzbd_nzo_aaaa";
    let slot = serde_json::json!({"nzo_id": item, "filename": "Distro", "status": "Paused", "priority": "High"});
    let queue = serde_json::json!({"queue": {"paused": false, "noofslots": 1, "slots": [slot]}});
    let on = |name: &str| {
        Mock::given(path("/api")).and(body_string_contains(format!("mode=queue&name={name}&value={item}")))
    };
    let json = |v: serde_json::Value| ResponseTemplate::new(200).set_body_json(v);
    on("pause").respond_with(json(serde_json::json!({"status": true, "nzo_ids": [item]}))).expect(1).mount(&srv).await;
    on("priority")
        .and(body_string_contains("value2=1"))
        .respond_with(json(serde_json::json!({"position": -1})))
        .expect(1)
        .mount(&srv)
        .await;
    Mock::given(path("/api"))
        .and(body_string_contains("mode=queue&limit="))
        .respond_with(json(queue))
        .mount(&srv)
        .await;

    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", &format!("kind=sabnzbd&name=nas&base_url={}&secret=k&enabled=on", srv.uri())))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    let uri = format!("/instances/{id}/queue");
    let post = async |data: &str| body(app.clone().oneshot(form(&uri, data)).await.unwrap()).await;

    // The state read right after the action: paused, hence a button to resume.
    let answer = app.clone().oneshot(form(&uri, &format!("item={item}&action=pause"))).await.unwrap();
    assert_eq!(answer.headers()["hx-reselect"], "#queue > *");
    let page = body(answer).await;
    assert!(page.contains(&format!(r##"id="act-{item}" hx-post="{uri}" hx-vals='{{"action":"resume"}}'"##)));
    assert!(
        page.contains(r#"aria-label="Reprendre Distro""#)
            && page.contains(r#"aria-label="Priorité de Distro : Haute""#)
    );
    // Four stops, on the third: only the others can be asked for.
    assert!(page.contains(r#"<input type="range" min="1" max="4" value="3""#));
    let asks = |action: &str| page.contains(&format!(r#"hx-vals='{{"action":"{action}"}}'"#));
    assert!(asks("low") && asks("normal") && asks("force") && !asks("high"));
    assert!(page.contains(r#"<button type="button" hidden data-stop="high">Haute</button>"#));
    assert!(page.contains(r#"<span class="ranked">, priorité haute</span>"#));
    assert_eq!(page.matches("data-flash").count(), 0, "nothing failed");

    for (data, message) in [
        (format!("item={item}&action=high"), "Ce téléchargement n&#39;est plus dans la file"),
        (format!("item={item},b&action=pause"), "Identifiant de téléchargement invalide"),
        (format!("item={item}&action=delete"), "Action inconnue"),
        (format!("item={item}&action=top"), "Action inconnue"),
    ] {
        let page = post(&data).await;
        assert!(page.contains(&format!(r#"role="alert" data-flash>{message}<"#)), "{data}");
    }

    // Like any change: only from our own origin.
    let mut foreign = form(&uri, &format!("item={item}&action=pause"));
    foreign.headers_mut().insert("origin", "https://ailleurs.example".parse().unwrap());
    assert_eq!(app.clone().oneshot(foreign).await.unwrap().status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_server_logo_carries_the_state_and_only_unusual_ones_are_written() {
    let (app, st) = app(true);
    for (kind, name) in [("sabnzbd", "un"), ("qbittorrent", "deux")] {
        app.clone()
            .oneshot(form(
                "/instances",
                &format!("kind={kind}&name={name}&base_url=http://127.0.0.1:9&username=a&secret=k&enabled=on"),
            ))
            .await
            .unwrap();
    }
    let html = async |uri: String| body(app.clone().oneshot(get_req(&uri)).await.unwrap()).await;
    for inst in st.store.list().unwrap() {
        let (id, software) = (inst.id, inst.kind.label());
        // The software name says it all: no badge behind it.
        let named = format!("<span>{software}</span>");
        for (state, word) in [("online", None), ("paused", Some("en pause")), ("error", Some("hors ligne"))] {
            st.hub.record(
                id,
                match state {
                    "error" => Err(anyhow::anyhow!("cut off")),
                    _ => Ok(crate::clients::Status { paused: state == "paused", speed_bps: 5, ..Default::default() }),
                },
            );
            let written =
                word.map(|w| format!(r#" <span class="state" data-state="{state}">{w}</span>"#)).unwrap_or_default();
            let (dashboard, page) = (html("/".into()).await, html(format!("/instances/{id}")).await);
            assert!(dashboard.contains(&format!("{named}{written}</span>")), "{state}");
            assert!(
                page.contains(&format!("{named}{written}\n</div>"))
                    || page.contains(&format!("{named}{written}</div>")),
                "{state}"
            );
            // In the menu: the logo colour, and the state for screen readers.
            assert!(dashboard.contains(&format!(r#"<a href="/instances/{id}" data-state="{state}""#)));
            assert!(!dashboard.contains(r#"class="dot""#) && !page.contains(r#"class="dot""#));
            // Pause and resume: on the instance page only.
            assert!(!dashboard.contains("/pause") && !dashboard.contains("/resume"));
            assert!(
                page.contains(&format!("/instances/{id}/pause")) || page.contains(&format!("/instances/{id}/resume"))
            );
        }
    }
}

/// Each limit states its direction, everywhere; SABnzbd sends nothing, it only has the first.
#[tokio::test]
async fn limits_say_which_way_they_apply() {
    use crate::clients::{Limit, Status};
    let (app, st) = app(true);
    let empty = wiremock::MockServer::start().await;
    for kind in ["sabnzbd", "qbittorrent"] {
        app.clone()
            .oneshot(form(
                "/instances",
                &format!("kind={kind}&name={kind}&base_url={}&username=a&secret=k&enabled=on", empty.uri()),
            ))
            .await
            .unwrap();
    }
    let list = st.store.list().unwrap();
    assert_eq!(list.len(), 2);
    // The first poll, failed, is done: it can no longer overwrite the simulated states.
    for inst in &list {
        tokio::time::timeout(Duration::from_secs(10), async {
            while st.hub.snapshot(inst.id).unwrap().last_error.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
    for (lang, down, up) in [("fr", "Limite DL", "Limite UP"), ("en", "DL limit", "UP limit")] {
        let html = async |uri: String| {
            let req = Request::get(uri).header("accept-language", lang).body(Body::empty()).unwrap();
            body(app.clone().oneshot(req).await.unwrap()).await
        };
        for inst in &list {
            let qbit = inst.kind.label() == "qBittorrent";
            st.hub.record(
                inst.id,
                Ok(Status {
                    limit: Limit::Bps(5 << 20),
                    up_limit: qbit.then_some(Limit::Bps(2 << 20)),
                    ..Default::default()
                }),
            );
            let page = html(format!("/instances/{}", inst.id)).await;
            for (label, dir, shown) in [(down, "down", true), (up, "up", qbit)] {
                // Same label and same arrow above the figure and the form.
                for end in ["</dt>", "</h2>"] {
                    assert_eq!(page.contains(&format!("#{dir}\"/></svg>{label}{end}")), shown, "{lang} {label}{end}");
                }
            }
            // Offline, the upload limit keeps its place.
            st.hub.record(inst.id, Err(anyhow::anyhow!("cut off")));
            assert_eq!(html(format!("/fragments/stats/{}", inst.id)).await.contains(&format!("{up}</dt>")), qbit);
            st.hub.record(
                inst.id,
                Ok(Status {
                    limit: Limit::Bps(5 << 20),
                    up_limit: qbit.then_some(Limit::Bps(2 << 20)),
                    ..Default::default()
                }),
            );
        }
        let dashboard = html("/".into()).await;
        assert_eq!(
            (
                dashboard.matches(&format!("{down} <span class=\"limit-badge\">")).count(),
                dashboard.matches(&format!("{up} <span class=\"limit-badge\">")).count()
            ),
            (2, 1),
            "{lang}"
        );
    }
}

#[tokio::test]
async fn a_failed_pause_returns_the_figures_with_the_error() {
    let (app, st) = app(true);
    app.clone()
        .oneshot(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k"))
        .await
        .unwrap();
    let id = st.store.list().unwrap()[0].id;
    let part = body(app.clone().oneshot(form(&format!("/instances/{id}/pause"), "")).await.unwrap()).await;
    assert!(!part.contains("<html") && part.contains("SABnzbd injoignable"));
}

/// The sign-in logo is drawn in the page, so that its electron can be seen leaving the nucleus.
/// A refused sign-in is announced like every other failure: the crossed circle and the thick border.
#[tokio::test]
async fn a_refused_sign_in_shows_the_crossed_circle() {
    let (app, _) = app(false);
    let page = body(app.oneshot(form("/login", "username=admin&password=nope")).await.unwrap()).await;
    let alert = page.split(r#"<p class="result alert" role="alert">"#).nth(1).expect("the message of a failure");
    let alert = alert.split("</p>").next().unwrap();
    assert!(alert.contains(r##"#circle-x"/></svg><span>"##) && alert.ends_with("</span>"), "{alert}");
}

#[tokio::test]
async fn the_sign_in_logo_has_its_moving_parts() {
    let (app, _) = app(false);
    let login = body(app.oneshot(get_req("/login")).await.unwrap()).await;
    for part in [r#"class="electron""#, r#"class="trail""#, r#"class="head""#] {
        assert_eq!(login.matches(part).count(), 1, "{part}");
    }
}

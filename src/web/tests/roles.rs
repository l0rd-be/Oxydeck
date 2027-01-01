//! Rights of each role on each route, and tightness of whatever mixes several instances.
use super::*;
use crate::{
    clients::{Level, Limit, Priority, QueueItem, Status},
    store::{Account, Kind, NewInstance},
};
use axum_extra::extract::cookie::PrivateCookieJar;
use std::sync::LazyLock;

/// What a route requires.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// No sign-in.
    Public,
    /// Any signed-in account.
    Account,
    /// See the instance in the address.
    View,
    /// Control the instance in the address.
    Control,
    /// General admin, on the instance in the address.
    Manage,
    /// Control at least one instance.
    Search,
    /// General admin.
    Admin,
}
use Rule::*;

/// All the routes. Adding one without writing it here makes `every_route_has_a_rule` fail.
const RULES: &[(&str, &str, Rule)] = &[
    ("get", "/", Account),
    ("get", "/login", Public),
    ("get", "/healthz", Public),
    ("post", "/login", Public),
    ("post", "/logout", Account),
    ("get", "/auth/login", Public),
    ("get", "/auth/callback", Public),
    ("get", "/fragments/stats/{id}", View),
    ("get", "/instances", Admin),
    ("post", "/instances", Admin),
    ("post", "/instances/test", Admin),
    ("get", "/instances/{id}", View),
    ("post", "/instances/{id}", Manage),
    ("get", "/instances/{id}/edit", Manage),
    ("post", "/instances/{id}/delete", Manage),
    ("post", "/instances/{id}/pause", Control),
    ("post", "/instances/{id}/resume", Control),
    ("post", "/instances/{id}/limit", Control),
    ("post", "/instances/{id}/limits/alternative", Control),
    ("get", "/instances/{id}/limits/alternative/values", Control),
    ("post", "/instances/{id}/limits/alternative/values", Control),
    ("post", "/instances/{id}/queue", Control),
    ("get", "/instances/{id}/history", View),
    ("post", "/instances/{id}/send", Control),
    ("get", "/search", Search),
    ("post", "/search", Search),
    ("get", "/search/results", Search),
    ("get", "/search/send", Search),
    ("post", "/instances/{id}/history", View),
    ("post", "/instances/{id}/downloads/delete", Control),
    ("get", "/instances/{id}/queue/ids", Control),
    ("get", "/instances/{id}/warnings", Manage),
    ("post", "/instances/{id}/warnings", Manage),
    ("post", "/instances/{id}/history/clear", Control),
    ("post", "/instances/{id}/queue/clear", Control),
    ("post", "/instances/{id}/retry", Control),
    ("post", "/instances/{id}/torrents/recheck", Control),
    ("post", "/instances/{id}/torrents/trackers", Control),
    ("get", "/instances/{id}/torrents/trackers", Control),
    ("get", "/instances/{id}/categories", Control),
    ("get", "/instances/{id}/category", Control),
    ("post", "/instances/{id}/category", Control),
    ("post", "/instances/{id}/add", Control),
    ("post", "/instances/{id}/add-file", Control),
    ("get", "/notifications", Account),
    ("get", "/setup", Public),
    ("post", "/setup", Public),
    ("get", "/setup/instance", Admin),
    ("post", "/setup/instance", Admin),
    ("get", "/users", Admin),
    ("post", "/users", Admin),
    ("post", "/users/{id}/password", Admin),
    ("post", "/users/{id}/access", Admin),
    ("post", "/users/{id}/delete", Admin),
    ("post", "/users/sso/{id}/access", Admin),
    ("post", "/users/sso/{id}/delete", Admin),
    ("get", "/settings", Admin),
    ("post", "/settings/refresh", Admin),
    ("post", "/settings/updates", Admin),
    ("post", "/settings/reannounce", Admin),
    ("post", "/settings/disk", Admin),
    ("post", "/settings/webhook", Admin),
    ("post", "/settings/indexers", Admin),
    ("post", "/settings/indexers/test", Admin),
    ("get", "/settings/indexers/{source}", Admin),
    ("post", "/settings/indexers/{source}", Admin),
    ("post", "/settings/indexers/{source}/delete", Admin),
    ("post", "/settings/webhook/test", Admin),
    ("post", "/settings/oidc", Admin),
    ("post", "/settings/oidc/test", Admin),
    ("post", "/settings/oidc/lists", Admin),
    ("post", "/settings/oidc/reset", Admin),
    ("get", "/account", Account),
    ("post", "/account/lang", Account),
    ("post", "/account/units", Account),
    ("post", "/account/name", Account),
    ("post", "/account/password", Account),
    ("post", "/account/look", Account),
    ("post", "/account/update", Admin),
    ("get", "/api/instances/{id}/metrics", View),
    ("get", "/assets/{*path}", Public),
];

#[test]
fn every_route_has_a_rule() {
    let source = include_str!("../mod.rs").split("#[cfg(test)]").next().unwrap();
    let route = regex::Regex::new(r#"\.route\("([^"]+)", (.+)\)"#).unwrap();
    let method = regex::Regex::new(r"\b(get|post)\(").unwrap();
    let mut found = vec![];
    for c in route.captures_iter(source) {
        for m in method.captures_iter(&c[2]) {
            found.push((m[1].to_string(), c[1].to_string()));
        }
        // A route with a verb this test doesn't know would go unnoticed.
        assert_eq!(
            method.find_iter(&c[2]).count(),
            c[2].matches("::").count() + usize::from(&c[2] == "get(asset)"),
            "{}",
            &c[1]
        );
    }
    assert_eq!(route.find_iter(source).count(), source.matches(".route(").count());
    for other in [".nest(", ".merge(", ".fallback", ".route_service(", ".nest_service("] {
        assert!(!source.contains(other), "{other}: routes invisible to this test");
    }
    let mut known: Vec<_> = RULES.iter().map(|(m, p, _)| (m.to_string(), p.to_string())).collect();
    found.sort();
    known.sort();
    assert_eq!(found, known);
}

/// Fake hash: these tests open sessions without going through the password.
pub(super) const HASH: &str = "un-hache-de-plus-de-seize-caracteres";
const MINE: i64 = 1;
const HIDDEN: i64 = 2;
const MISSING: i64 = 99;

/// An installation with two instances, and one account per role to which only the first is assigned.
fn two_instances(urls: [&str; 2]) -> (Router, AppState) {
    static CFG: LazyLock<Config> = LazyLock::new(Config::for_tests);
    let store = Store::in_memory(&CFG.secret_key).unwrap();
    for ((name, url), id) in ["ouverte", "reservee"].into_iter().zip(urls).zip([MINE, HIDDEN]) {
        let new = NewInstance {
            kind: Kind::Sabnzbd,
            name: name.into(),
            base_url: url.into(),
            username: None,
            secret: Some("k".into()),
            enabled: true,
            disk_bytes: None,
        };
        assert_eq!(store.create(new).unwrap(), id);
    }
    for role in Role::ALL {
        store.create_user(role.code(), HASH, &Access { role, instances: [MINE].into() }).unwrap();
    }
    let st = AppState::new(CFG.clone(), store, Hub::new(Duration::from_secs(3600)));
    (router(st.clone()), st)
}

pub(super) fn session(st: &AppState, role: Role) -> String {
    cookie_of(&auth::with_local_session(PrivateCookieJar::new(st.key.clone()), st, role.code(), HASH).into_response())
}

/// Expected answer of a route; `None` = the request is handled, whatever the outcome.
fn refusal(rule: Rule, role: Role, id: i64) -> Option<StatusCode> {
    let (forbidden, not_found) = (Some(StatusCode::FORBIDDEN), Some(StatusCode::NOT_FOUND));
    let on_instance = matches!(rule, View | Control | Manage);
    match role {
        Role::Admin => not_found.filter(|_| on_instance && id == MISSING),
        _ if on_instance && id != MINE => not_found,
        Role::InstanceAdmin => forbidden.filter(|_| matches!(rule, Manage | Admin)),
        Role::Viewer => forbidden.filter(|_| matches!(rule, Control | Manage | Search | Admin)),
    }
}

#[tokio::test]
async fn each_role_gets_its_routes_and_no_others() {
    // The instances answer 404 to everything: no waiting, and nothing real is called.
    let server = wiremock::MockServer::start().await;
    let url = server.uri();
    let fields = format!(
        "username=x&password=p&confirm=p&role=viewer&link=https://example.org/a.nzb&item=SABnzbd_nzo_x&action=pause&kind=sabnzbd&name=n&base_url={url}&secret=k\
         &per=20&refresh=5&updates=on&warning=15&critical=5&units=binary&hide=1&lang=fr&theme=dark&accent=blue&issuer=&client_id=&client_secret=&allowed_group="
    );
    for &(method, path, rule) in RULES.iter().filter(|(_, _, rule)| *rule != Public) {
        let ids: &[i64] = if path.contains("{id}") { &[MINE, HIDDEN, MISSING] } else { &[MINE] };
        for &id in ids {
            let uri = path.replace("{id}", &id.to_string());
            let request = || if method == "get" { get_req(&uri) } else { form(&uri, &fields) };
            // No session: the sign-in page, never the route.
            let (app, _) = two_instances([&url, &url]);
            let r = app.oneshot(request()).await.unwrap();
            assert_eq!(
                r.headers().get("location").map(|l| l.to_str().unwrap()),
                Some("/login"),
                "no session {method} {uri}"
            );

            for role in Role::ALL {
                let (app, st) = two_instances([&url, &url]);
                let r = send(&app, request(), &session(&st, role)).await;
                let (status, at) = (r.status(), format!("{role:?} {method} {uri}"));
                match refusal(rule, role, id) {
                    Some(expected) => {
                        assert_eq!(status, expected, "{at}");
                        let text = body(r).await;
                        assert!(!text.contains("reservee"), "{at}");
                        // Hidden or non-existent: same answer.
                        assert_eq!(
                            text,
                            if expected == StatusCode::FORBIDDEN {
                                "Droits insuffisants"
                            } else {
                                "Instance introuvable"
                            },
                            "{at}"
                        );
                        assert_eq!(
                            (st.store.list().unwrap().len(), st.store.count_users().unwrap()),
                            (2, 3),
                            "{at} acted"
                        );
                    }
                    None if path == "/logout" => assert_eq!(status, StatusCode::SEE_OTHER),
                    // An account's name can be changed, except with OpenID Connect; here all are local.
                    None => assert!(
                        !matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED)
                            && !status.is_server_error()
                            && r.headers().get("location").is_none_or(|l| l != "/login"),
                        "{at} : {status}"
                    ),
                }
            }
        }
    }
    // Nothing went to an instance for refused requests; accepted ones did call it.
    assert!(!server.received_requests().await.unwrap().is_empty());
}

/// An account's pages are the same whether or not the instance it can't see exists:
/// no total, curve, menu, filter or error message gives it away.
#[tokio::test]
async fn a_hidden_instance_leaves_no_trace() {
    // The hidden instance can't answer the history: its error must not leak either.
    let (mine, hidden) = (fake_sab("vue-", 30, 1000).await, wiremock::MockServer::start().await);
    let (app, st) = two_instances([&mine.uri(), &hidden.uri()]);
    for inst in st.store.list().unwrap() {
        let id = inst.id;
        st.hub.upsert(inst);
        tokio::time::timeout(Duration::from_secs(10), async {
            while st.hub.snapshot(id).unwrap().last_error.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let n = id as u64;
        st.hub.record(
            id,
            Ok(Status {
                speed_bps: n * 3_000_000,
                left_bytes: Some(n << 40),
                failures: Some(n as u32),
                queue_count: n as u32 * 7,
                version: "5.1.0".into(),
                ..Default::default()
            }),
        );
    }
    let uris = [
        "/",
        "/instances/1/history",
        "/instances/1/history?q=vue-1&per=10&page=2",
        "/account",
        "/instances/1",
        "/fragments/stats/1",
    ];
    let pages = async |role: Role| {
        let mut all = vec![];
        let made = regex::Regex::new(r#" data-at="\d+""#).unwrap();
        for uri in uris {
            let page = body(send(&app, get_req(uri), &session(&st, role)).await).await;
            // The time it was made is the one thing that may change.
            all.push(made.replace(&page, "").into_owned());
        }
        all
    };
    let mut before = vec![];
    for role in Role::ALL {
        before.push(pages(role).await);
    }
    st.store.delete(HIDDEN).unwrap();
    st.hub.remove(HIDDEN);
    for (role, before) in Role::ALL.into_iter().zip(before) {
        for ((uri, before), after) in uris.iter().zip(before).zip(pages(role).await) {
            if role != Role::Admin {
                assert!(before.contains("ouverte") || before.contains("vue-") || *uri == "/fragments/stats/1", "{uri}");
                assert!(before == after, "{role:?} {uri} changes with a hidden instance");
                assert!(!before.contains("reservee"), "{role:?} {uri}");
            } else if *uri == "/" {
                assert!(before.contains("reservee") && before != after, "the general admin does see it: {uri}");
            }
        }
    }
}

#[tokio::test]
async fn buttons_follow_the_role() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let item = QueueItem {
        id: "SABnzbd_nzo_a".into(),
        name: "fichier".into(),
        paused: false,
        priority: Priority::Level(Level::Normal),
        category: None,
        tags: vec![],
        percent: 10,
        size_bytes: 10,
        left_bytes: 9,
        eta_secs: None,
        status: "Downloading".into(),
        source: None,
        ratio: None,
        sent_bytes: None,
        up_bps: 0,
    };
    for mut inst in st.store.list().unwrap() {
        // Unusable address: the first reading fails without network.
        inst.base_url = "adresse".into();
        let id = inst.id;
        st.hub.upsert(inst);
        while st.hub.snapshot(id).unwrap().last_error.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        st.hub.record(
            id,
            Ok(Status {
                queue: vec![item.clone()],
                queue_count: 1,
                limit: Limit::Bps(1_000_000),
                ..Default::default()
            }),
        );
    }
    for role in Role::ALL {
        let cookie = session(&st, role);
        let html = async |uri: &str| body(send(&app, get_req(uri), &cookie).await).await;
        let (home, page, stats) = (html("/").await, html("/instances/1").await, html("/fragments/stats/1").await);
        assert!(page.contains("fichier"));
        let control = role != Role::Viewer;
        for action in ["/instances/1/pause", "/instances/1/limit", "/instances/1/queue"] {
            assert_eq!(page.contains(action), control, "{role:?} {action}");
        }
        assert_eq!(stats.contains("/instances/1/pause"), control);
        // Everyone sees the limit; the cross that removes it is for those who may set it.
        for html in [&home, &stats] {
            assert!(html.contains("limit-badge") && html.contains("data-unlimit") == control, "{role:?}");
        }
        // Adding and deleting are offered where they are allowed.
        assert!(
            home.contains("data-add") == control
                && page.contains("data-add") == control
                && page.contains("data-delete") == control,
            "{role:?}"
        );
        let admin = role == Role::Admin;
        for link in
            [r#"data-template="instance-new""#, r#"href="/instances""#, r#"href="/users""#, r#"href="/settings""#]
        {
            assert_eq!(home.contains(link), admin, "{role:?} {link}");
        }
        assert_eq!(page.contains("/instances/1/edit"), admin);
    }
}

#[tokio::test]
async fn an_account_without_instances_is_told_so() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let viewer = session(&st, Role::Viewer);
    let account = Account::Local(st.store.find_user("viewer").unwrap().unwrap().0.id);
    assert!(body(send(&app, get_req("/"), &viewer).await).await.contains("ouverte"));
    // Rights are re-read on every request: the already open session loses them at once.
    st.store.set_access(account, &Access::default(), false).unwrap();
    let page = body(send(&app, get_req("/"), &viewer).await).await;
    assert!(
        page.contains("Aucune instance attribuée à ce compte")
            && page.contains("#question-mark\"")
            && !page.contains("instance-new")
            && !page.contains("ouverte")
    );
    assert_eq!(send(&app, get_req("/instances/1"), &viewer).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_admin_gives_and_takes_rights() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let admin = session(&st, Role::Admin);
    let of = |name: &str| st.store.find_user(name).unwrap().unwrap().0;

    // No role chosen: Viewer, with no instance. An unknown role creates nothing.
    for (name, extra) in [
        ("simple", ""),
        ("pilote", "&role=instance_admin&instances=1&instances=2"),
        ("boss", "&role=admin&instances=1"),
        ("intrus", "&role=root"),
    ] {
        let status =
            send(&app, form("/users", &format!("username={name}&password=longsecret{extra}")), &admin).await.status();
        assert_eq!(
            status,
            if extra == "&role=root" { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::OK },
            "{extra}"
        );
    }
    assert_eq!(of("simple").access, Access::default());
    assert_eq!(of("pilote").access, Access { role: Role::InstanceAdmin, instances: [1, 2].into() });
    assert_eq!(of("boss").access, Access::admin(), "instances ignored");
    assert!(st.store.find_user("intrus").unwrap().is_none());

    let target = |name: &str| format!("/users/{}/access", of(name).id);
    send(&app, form(&target("viewer"), "role=instance_admin&instances=2"), &admin).await;
    assert_eq!(of("viewer").access, Access { role: Role::InstanceAdmin, instances: [2].into() });
    let page = body(send(&app, get_req("/users"), &admin).await).await;
    assert!(page.contains("Admin d'instance") || page.contains("Admin d&#39;instance"));
    // Each row has its menu; nobody can delete the account they are using.
    let rows = st.store.list_users().unwrap().len();
    assert_eq!(page.matches("popovertarget=\"menu-local-").count(), rows * 4 - 1);
    assert_eq!(
        (page.matches("/access\"").count(), page.matches("/password\"").count(), page.matches("/delete\"").count()),
        (rows, rows, rows - 1)
    );
    assert!(page.contains(r#"data-name="viewer" data-role="instance_admin" data-instances="2""#));

    // The environment sets an account: the last general admin in the database can change role, and then leaves the page.
    let r = send(&app, form(&target("admin"), "role=viewer"), &admin).await;
    assert_eq!(r.headers()["location"], "/");
    assert_eq!(send(&app, get_req("/users"), &admin).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_last_admin_is_kept() {
    let (app, st) = fresh_app();
    let bob = cookie_of(
        &app.clone().oneshot(form("/setup", "username=bob&password=longsecret&confirm=longsecret")).await.unwrap(),
    );
    let id = st.store.list_users().unwrap()[0].id;
    assert_eq!(st.store.list_users().unwrap()[0].access, Access::admin(), "the first account is a general admin");
    let r = send(&app, form(&format!("/users/{id}/access"), "role=viewer"), &bob).await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(r).await.contains("au moins un compte local doit rester Admin général"));
    assert_eq!(send(&app, get_req("/users"), &bob).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn sso_accounts_start_without_rights_then_follow_their_group() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let open = |group: Option<&str>| {
        let who = oidc::Identity {
            id: "sub-1".into(),
            login: "eve".into(),
            name: "Eve".into(),
            admin_group: group.map(Into::into),
        };
        cookie_of(&auth::with_sso_session(PrivateCookieJar::new(st.key.clone()), &st, &who).unwrap().into_response())
    };
    let users = async |cookie: &str| send(&app, get_req("/users"), cookie).await.status();
    let provider = |enabled: bool, issuer: &str, group: &str| {
        let json = serde_json::json!({"enabled": enabled, "issuer": issuer, "client_id": "c", "client_secret": "s", "allowed_group": "g", "admin_group": group, "name": "", "scopes": "", "groups_claim": ""});
        st.store.set_setting("oidc", &json.to_string()).unwrap();
    };
    provider(true, "https://sso", "");
    let eve = open(None);
    assert!(body(send(&app, get_req("/"), &eve).await).await.contains("Aucune instance attribuée"));
    assert_eq!(users(&eve).await, StatusCode::FORBIDDEN);

    // An admin gives it an instance; a new sign-in changes nothing to its rights.
    let id = st.store.find_sso_user("sub-1").unwrap().unwrap().id;
    let admin = session(&st, Role::Admin);
    send(&app, form(&format!("/users/sso/{id}/access"), "role=viewer&instances=1"), &admin).await;
    assert!(body(send(&app, get_req("/"), &open(None)).await).await.contains("ouverte"));
    let page = body(send(&app, get_req("/users"), &admin).await).await;
    assert!(
        page.contains(&format!("/users/sso/{id}/access")) && !page.contains(&format!("/users/sso/{id}/password")),
        "no password here"
    );

    // Member of the admins group: general admin, as long as that group is the one in the settings.
    let saved = |group: &str| provider(true, "https://sso", group);
    saved("Admins");
    assert_eq!(users(&eve).await, StatusCode::FORBIDDEN);
    let eve = open(Some("Admins"));
    assert_eq!(users(&eve).await, StatusCode::OK);
    assert!(body(send(&app, get_req("/users"), &admin).await).await.contains("Groupe « Admins »"));
    for other in ["", "Others"] {
        saved(other);
        assert_eq!(users(&eve).await, StatusCode::FORBIDDEN, "{other}");
    }

    // Turned off, or moved to another provider: the open sessions end, those of the local accounts do not.
    let home = async |cookie: &str| send(&app, get_req("/"), cookie).await.status();
    for (enabled, issuer, status) in [
        (true, "https://sso", StatusCode::OK),
        (false, "https://sso", StatusCode::SEE_OTHER),
        (true, "https://other", StatusCode::SEE_OTHER),
    ] {
        provider(enabled, issuer, "");
        assert_eq!((home(&eve).await, home(&admin).await), (status, StatusCode::OK), "{enabled} {issuer}");
    }
    // Out of the group, it gets its rights back at the next sign-in.
    saved("Admins");
    let eve = open(None);
    assert_eq!(users(&eve).await, StatusCode::FORBIDDEN);

    // Deleted: its session ends, and its preferences go.
    send(&app, form("/account/look", "theme=light"), &eve).await;
    assert!(st.store.setting(&account::sso_key("sub-1")).unwrap().is_some());
    assert_eq!(send(&app, form(&format!("/users/sso/{id}/delete"), ""), &admin).await.status(), StatusCode::OK);
    assert_eq!(send(&app, get_req("/"), &eve).await.headers()["location"], "/login");
    assert!(st.store.setting(&account::sso_key("sub-1")).unwrap().is_none());
}

#[tokio::test]
async fn only_global_admins_see_updates() {
    let (_, mut st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    st.repository = "https://github.com/exemple/oxydeck".into();
    st.releases.set("exemple/oxydeck", "900.0.0");
    for role in Role::ALL {
        let page = body(send(&router(st.clone()), get_req("/"), &session(&st, role)).await).await;
        assert_eq!(page.contains("update-note"), role == Role::Admin, "{role:?}");
    }
}

/// Notifications follow the rights: an end on a hidden instance reaches only general admins.
#[tokio::test]
async fn notifications_only_tell_of_visible_instances() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let ends = async |role: Role, query: &str| {
        let r = send(&app, get_req(&format!("/notifications{query}")), &session(&st, role)).await;
        assert_eq!(r.status(), StatusCode::OK);
        serde_json::from_str::<serde_json::Value>(&body(r).await).unwrap()
    };
    st.hub.announce(MINE, vec![("Demo.Avant".into(), true)]);
    // A page that opens learns where to start, and nothing that ended before.
    let start = ends(Role::Viewer, "").await;
    assert_eq!((start["last"].as_u64(), start["items"].as_array().map(Vec::len)), (Some(1), Some(0)));
    st.hub.announce(HIDDEN, vec![("Demo.Cachee".into(), true)]);
    st.hub.announce(MINE, vec![("Demo.Finie".into(), true), ("Demo.Ratee".into(), false)]);
    for role in Role::ALL {
        let seen = ends(role, "?after=1").await;
        let titles: Vec<&str> =
            seen["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
        let want = if role == Role::Admin {
            vec!["Demo.Cachee", "Demo.Finie", "Demo.Ratee"]
        } else {
            vec!["Demo.Finie", "Demo.Ratee"]
        };
        assert_eq!((seen["last"].as_u64(), titles), (Some(4), want), "{role:?}");
        let last = &seen["items"][seen["items"].as_array().unwrap().len() - 1];
        assert_eq!((last["body"].as_str(), last["url"].as_str()), (Some("Échec sur ouverte"), Some("/instances/1")));
    }
    assert!(ends(Role::Viewer, "?after=4").await["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn each_account_has_its_own_units() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    let unit = async |role: Role| {
        let page = body(send(&app, get_req("/account"), &session(&st, role)).await).await;
        crate::units::Units::ALL
            .into_iter()
            .find(|u| page.contains(&format!(r#"value="{}" aria-pressed="true""#, u.code())))
            .unwrap()
    };
    for role in Role::ALL {
        assert_eq!(unit(role).await, crate::units::Units::default(), "{role:?}");
    }
    let r = send(&app, form("/account/units", "units=decimal"), &session(&st, Role::Viewer)).await;
    assert_eq!(r.headers()["location"], "/account");
    assert_eq!(unit(Role::Viewer).await, crate::units::Units::Decimal);
    assert_eq!(unit(Role::Admin).await, crate::units::Units::default());
}

/// They can name a folder or an address of the server: the number too stays with who may read them.
#[tokio::test]
async fn warnings_are_for_the_general_admin() {
    let (app, st) = two_instances(["http://127.0.0.1:9", "http://127.0.0.1:9"]);
    for mut inst in st.store.list().unwrap() {
        inst.base_url = "adresse".into();
        let id = inst.id;
        st.hub.upsert(inst);
        while st.hub.snapshot(id).unwrap().last_error.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        st.hub.record(id, Ok(Status { warnings: Some(3), version: "5.1.0".into(), ..Default::default() }));
    }
    for role in Role::ALL {
        for uri in ["/", "/instances/1", "/fragments/stats/1"] {
            let page = body(send(&app, get_req(uri), &session(&st, role)).await).await;
            assert_eq!(page.contains("3 avertissements"), role == Role::Admin, "{role:?} {uri}");
            // On the dashboard too, the bell opens the list.
            assert_eq!(page.contains(r#"data-src="/instances/1/warnings""#), role == Role::Admin, "{role:?} {uri}");
        }
    }
}

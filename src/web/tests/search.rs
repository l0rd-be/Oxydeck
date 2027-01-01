//! Search through the fake Prowlarr of `examples/mock.rs`, and sending to the fake instances.
use super::{downloads::with_mocks, roles::HASH, *};
use crate::clients::mock_tests::{
    mock::{self, JACKETT_KEY, PROWLARR_KEY},
    serve,
};

/// Everything a page says, with its status; never the key nor a link of Prowlarr.
async fn go(app: &Router, req: Request<Body>) -> (StatusCode, String) {
    let r = app.clone().oneshot(req).await.unwrap();
    let (status, text) = (r.status(), body(r).await);
    for secret in [PROWLARR_KEY, JACKETT_KEY, "/dl/", "/download", "indexer.example", "demo-indexer"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    (status, text)
}

async fn searching() -> (Router, AppState) {
    let (app, st) = with_mocks(true).await;
    let url = serve(mock::prowlarr_app()).await;
    let r = go(&app, form("/settings/indexers/prowlarr", &format!("url={url}&key={PROWLARR_KEY}"))).await;
    assert_eq!(r.0, StatusCode::SEE_OTHER);
    (app, st)
}

/// Number of the result whose row has this title.
fn item(page: &str, title: &str) -> String {
    let row = page.split("<tr>").find(|r| r.contains(&format!("title=\"{title}\""))).unwrap();
    row.split("item=").nth(1).unwrap().split('"').next().unwrap().to_string()
}

#[tokio::test]
async fn prowlarr_settings_are_tested_then_saved() {
    let (app, st) = with_mocks(true).await;
    let home = async || go(&app, get_req("/")).await.1;
    assert!(!home().await.contains("href=\"/search\""));
    assert!(go(&app, get_req("/search")).await.1.contains("/settings?open=indexers#indexers"));
    assert!(go(&app, form("/search", "q=x")).await.1.contains("Ni Prowlarr"));

    let url = serve(mock::prowlarr_app()).await;
    let test = async |fields: &str| go(&app, form("/settings/indexers/prowlarr/test", fields)).await.1;
    assert!(test(&format!("url={url}&key={PROWLARR_KEY}")).await.contains("2 indexeurs activés"));
    assert!(test(&format!("url={url}&key=x")).await.contains("refuse la clé"));
    assert!(st.store.setting("prowlarr").unwrap().is_none());

    let save = async |fields: &str| go(&app, form("/settings/indexers/prowlarr", fields)).await;
    for bad in [format!("url={url}&key="), "url=nowhere&key=k".to_string()] {
        let (status, page) = save(&bad).await;
        assert!(status == StatusCode::UNPROCESSABLE_ENTITY && page.contains("Rien n"), "{bad}");
    }
    assert_eq!(save(&format!("url={url}/&key=+{PROWLARR_KEY}+")).await.0, StatusCode::SEE_OTHER);
    assert!(home().await.contains("href=\"/search\""));
    let page = go(&app, get_req("/settings")).await.1;
    assert!(page.contains(&url) && page.contains("Inchangé si vide"));
    // Left empty, the key is the saved one, but never for another server.
    assert!(test(&format!("url={url}&key=")).await.contains("2 indexeurs"));
    assert!(test("url=http://127.0.0.1:9&key=").await.contains("saisissez à nouveau la clé"));

    // An empty address removes it all.
    assert_eq!(save("url=&key=").await.0, StatusCode::SEE_OTHER);
    assert!(st.store.setting("prowlarr").unwrap().is_none());
}

#[tokio::test]
async fn results_are_sorted_filtered_then_sent() {
    let (app, st) = searching().await;
    let page = go(&app, form("/search", "q=The+Hills")).await.1;
    let at = |page: &str, title: &str| page.find(&format!("title=\"The.Hills.{title}.Demo\""));
    assert!(page.contains("15 résultats"));
    assert!(at(&page, "1080p.WEB") < at(&page, "2160p.WEB") && at(&page, "2160p.WEB") < at(&page, "2160p.WEB.Usenet"));

    let search = item(&page, "The.Hills.1080p.WEB.Demo").split('-').next().unwrap().to_string();
    let shown = async |rest: &str| go(&app, get_req(&format!("/search/results?search={search}{rest}"))).await.1;
    let sized = shown("&sort=size&kind=").await;
    assert!(at(&sized, "2160p.WEB.Usenet") < at(&sized, "2160p.WEB") && at(&sized, "2160p.WEB.Usenet").is_some());
    let nzb = shown("&sort=date&kind=sabnzbd").await;
    assert!(nzb.contains("5 résultats") && at(&nzb, "2160p.WEB").is_none());
    // Several categories add up; a filter that leaves nothing keeps the filters on the page.
    let some = shown("&topic=tv&topic=books&topic=odd&kind=").await;
    assert!(
        some.contains("4 résultats") && at(&some, "Audiobook").is_some() && at(&some, "S01E01.1080p.WEB").is_some()
    );
    assert!(at(&some, "S01E01.Anime.1080p").is_none(), "{some}");
    let busy = shown("&seeds=50&peers=50&sort=peers").await;
    assert!(busy.contains("2 résultats") && at(&busy, "1080p.WEB") < at(&busy, "PC.Game"), "{busy}");
    let none = shown("&seeds=100&topic=music").await;
    assert!(
        none.contains("Aucun résultat")
            && none.contains("id=\"found-tv\" hx-swap-oob=\"true\">1<")
            && !none.contains("<table")
    );
    assert!(shown("&seeds=5&kind=sabnzbd").await.contains("5 résultats"));
    // A number stays that of its result, whatever the order.
    assert_eq!(item(&nzb, "The.Hills.2160p.WEB.Usenet.Demo"), item(&page, "The.Hills.2160p.WEB.Usenet.Demo"));

    // Instance 1 is SABnzbd, instance 2 is qBittorrent: the file of a torrent, a magnet link, the address of an NZB.
    let long = "The.Hills.1080p.BluRay.With.A.Really.Very.Long.Name.To.Check.That.The.Table.Cuts.It.Properly.Demo";
    for (title, id, other) in
        [("The.Hills.2160p.WEB.Demo", 2, 1), (long, 2, 1), ("The.Hills.2160p.WEB.Usenet.Demo", 1, 2)]
    {
        let item = item(&page, title);
        let dialog = go(&app, get_req(&format!("/search/send?item={item}"))).await.1;
        assert!(
            dialog.contains(&format!("/instances/{id}/send")) && dialog.contains("<option>tv</option>"),
            "{dialog}"
        );
        let (status, _) = go(&app, form(&format!("/instances/{other}/send"), &format!("item={item}"))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, text) =
            go(&app, form(&format!("/instances/{id}/send"), &format!("item={item}&category=tv"))).await;
        assert!(status == StatusCode::OK && text.contains("Envoyé à"), "{text}");
        let status = st.hub.snapshot(id).unwrap().status.unwrap();
        assert!(
            status.queue.iter().any(|q| q.name.starts_with(title) && q.category.as_deref() == Some("tv")),
            "{title}"
        );
    }

    let gone = item(&page, "The.Hills.720p.WEB.Demo");
    let (status, text) = go(&app, form("/instances/2/send", &format!("item={gone}"))).await;
    assert!(status == StatusCode::UNPROCESSABLE_ENTITY && text.contains("plus disponible"), "{text}");
    for odd in ["", "x", "1", "1-999", "999-0"] {
        let (status, _) = go(&app, form("/instances/2/send", &format!("item={odd}"))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{odd}");
    }
    assert!(go(&app, form("/search", "q=nothing")).await.1.contains("Rien ne correspond"));
    assert!(go(&app, form("/search", "q=+")).await.1.contains("200 caractères"));
}

/// What is chosen before the search is asked of the indexers; beyond it, the page says to search again.
#[tokio::test]
async fn a_search_asks_for_what_is_chosen() {
    const AGAIN: &str = "relancez la recherche";
    let (app, _) = searching().await;
    let page = go(&app, get_req("/search")).await.1;
    assert!(page.contains("name=\"kind\"") && page.contains("name=\"seeds\"") && page.contains("value=\"books\""));
    assert_eq!(go(&app, get_req("/search/results?topic=tv")).await.0, StatusCode::NO_CONTENT);

    let page = go(&app, form("/search", "q=Hills&kind=sabnzbd&topic=movies&topic=books&seeds=10")).await.1;
    assert!(page.contains("3 résultats") && !page.contains(AGAIN), "{page}");
    // Not searched for is not zero.
    for (topic, n) in [("movies", "2"), ("books", "1"), ("tv", "")] {
        assert!(page.contains(&format!("id=\"found-{topic}\" hx-swap-oob=\"true\">{n}<")), "{topic}");
    }
    let search = item(&page, "Hills.Book.EPUB.Demo").split('-').next().unwrap().to_string();
    for (rest, results, again) in [
        ("&kind=sabnzbd&topic=books", "1 résultat<", false),
        ("&kind=sabnzbd&topic=books&topic=tv", "1 résultat<", true),
        ("&kind=sabnzbd", "3 résultats", true),
        ("&topic=books", "1 résultat<", true),
    ] {
        let shown = go(&app, get_req(&format!("/search/results?search={search}{rest}"))).await.1;
        assert!(shown.contains(results) && shown.contains(AGAIN) == again, "{rest}: {shown}");
    }
    // What is filed nowhere has no number to ask for.
    let page = go(&app, form("/search", "q=Hills&topic=other")).await.1;
    assert!(page.contains("1 résultat<") && page.contains("Unsorted") && !page.contains(AGAIN));
}

/// The results of an account are its own, and only for what its instances can take.
#[tokio::test]
async fn results_stay_with_their_account() {
    let (_, st) = searching().await;
    let cookie = |name: &str, instance: i64| {
        let access = Access { role: Role::InstanceAdmin, instances: [instance].into() };
        st.store.create_user(name, HASH, &access).unwrap();
        let jar = axum_extra::extract::cookie::PrivateCookieJar::new(st.key.clone());
        cookie_of(&auth::with_local_session(jar, &st, name, HASH).into_response())
    };
    let (ann, bob) = (cookie("ann", 2), cookie("bob", 2));
    let cfg = Config { auth_none: false, ..(*st.cfg).clone() };
    let app = router(AppState { cfg: std::sync::Arc::new(cfg), ..st.clone() });
    let page = body(send(&app, form("/search", "q=Hills"), &ann).await).await;
    assert!(page.contains("10 résultats") && !page.contains("Usenet") && !page.contains("relancez"), "{page}");
    let item = item(&page, "Hills.2160p.WEB.Demo");
    for (who, expected) in [(&bob, StatusCode::UNPROCESSABLE_ENTITY), (&ann, StatusCode::OK)] {
        let r = send(&app, get_req(&format!("/search/send?item={item}")), who).await;
        assert_eq!(r.status(), expected);
        let r = send(&app, form("/instances/2/send", &format!("item={item}")), who).await;
        assert_eq!(r.status(), expected);
    }
}

/// Jackett alone, then beside Prowlarr.
#[tokio::test]
async fn jackett_is_searched_too() {
    let (app, st) = with_mocks(true).await;
    let url = serve(mock::jackett_app()).await;
    let test =
        async |key: &str| go(&app, form("/settings/indexers/jackett/test", &format!("url={url}&key={key}"))).await.1;
    assert!(test("x").await.contains("Jackett refuse la clé"));
    assert!(test(JACKETT_KEY).await.contains("2 indexeurs activés"));
    let save = async |app_: &str, url: &str, key: &str| {
        let r = go(&app, form(&format!("/settings/indexers/{app_}"), &format!("url={url}&key={key}"))).await;
        assert_eq!(r.0, StatusCode::SEE_OTHER);
    };
    save("jackett", &url, JACKETT_KEY).await;
    assert_eq!(go(&app, form("/settings/indexers/other", "url=&key=")).await.0, StatusCode::BAD_REQUEST);
    let page = go(&app, get_req("/search")).await.1;
    assert!(page.contains("name=\"q\"") && page.contains("/settings?open=indexers#indexers"));

    let search = async |fields: &str| go(&app, form("/search", fields)).await.1;
    let page = search("q=Hills").await;
    assert!(page.contains("3 résultats") && page.contains("Demo Tracker") && !page.contains("échoué"), "{page}");
    assert!(search("q=Hills&topic=books").await.contains("1 résultat<"));
    assert!(search("q=Hills&kind=sabnzbd").await.contains("que des torrents"));
    // The names of the indexers that failed, never their errors. Filtering keeps them.
    let partial = search("q=partial").await;
    assert!(partial.contains("3 résultats") && partial.contains("échoué : Demo Second"), "{partial}");
    let id = item(&partial, "partial.Comic.Tracker.Demo").split('-').next().unwrap().to_string();
    assert!(go(&app, get_req(&format!("/search/results?search={id}&topic=tv"))).await.1.contains("Demo Second"));

    for title in ["Hills.1080p.WEB.Tracker.Demo", "Hills.S02E01.1080p.Tracker.Demo"] {
        let item = item(&page, title);
        let (status, text) = go(&app, form("/instances/2/send", &format!("item={item}&category=tv"))).await;
        assert!(status == StatusCode::OK && text.contains("Envoyé à"), "{text}");
        let status = st.hub.snapshot(2).unwrap().status.unwrap();
        assert!(status.queue.iter().any(|q| q.name.starts_with(title)), "{title}");
    }

    save("prowlarr", &serve(mock::prowlarr_app()).await, PROWLARR_KEY).await;
    let both = search("q=Hills").await;
    assert!(both.contains("18 résultats") && both.contains("Demo Usenet") && both.contains("Demo Tracker"));
    assert!(search("q=Hills&kind=sabnzbd").await.contains("5 résultats"));
    // One of them gone: its error beside the results of the other.
    save("jackett", "http://127.0.0.1:9", "k").await;
    let one = search("q=Hills").await;
    assert!(one.contains("15 résultats") && one.contains("Jackett est injoignable"), "{one}");
    save("prowlarr", "http://127.0.0.1:9", "k").await;
    assert!(search("q=Hills").await.contains("role=\"alert\""));
    // A result whose application was removed since can no longer be fetched.
    save("jackett", "", "").await;
    let item = item(&both, "Hills.1080p.WEB.Tracker.Demo");
    assert_eq!(go(&app, form("/instances/2/send", &format!("item={item}"))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
}

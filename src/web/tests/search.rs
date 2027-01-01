//! Search through the fake Prowlarr of `examples/mock.rs`, and sending to the fake instances.
use super::{downloads::with_mocks, roles::HASH, *};
use crate::{
    clients::mock_tests::{
        mock::{self, JACKETT_KEY, PROWLARR_KEY},
        serve,
    },
    indexers::Source,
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
    let url = serve(mock::prowlarr_app("", true)).await;
    let r = go(&app, form("/settings/indexers", &format!("kind=prowlarr&url={url}&key={PROWLARR_KEY}"))).await;
    assert_eq!(r.0, StatusCode::OK);
    (app, st)
}

fn sources(st: &AppState) -> Vec<Source> {
    Source::all(&st.store).unwrap()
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
    assert!(go(&app, form("/search", "q=x")).await.1.contains("Aucun indexeur n"));

    let url = serve(mock::prowlarr_app("", true)).await;
    let post = async |to: &str, fields: &str| {
        go(&app, form(&format!("/settings/indexers{to}"), &format!("kind=prowlarr&{fields}"))).await
    };
    let test = async |fields: &str| post("/test", fields).await.1;
    assert!(test(&format!("url={url}&key={PROWLARR_KEY}")).await.contains("2 indexeurs activés"));
    assert!(test(&format!("url={url}&key=x")).await.contains("refuse la clé"));
    assert!(st.store.setting("indexers").unwrap().is_none());

    for bad in [format!("url={url}&key="), "url=nowhere&key=k".to_string(), "url=&key=k".to_string()] {
        assert_eq!(post("", &bad).await.0, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    assert_eq!(post("", &format!("url={url}/&key=+{PROWLARR_KEY}+")).await.0, StatusCode::OK);
    assert!(home().await.contains("href=\"/search\""));
    let page = go(&app, get_req("/settings")).await.1;
    assert!(page.contains(&url) && page.contains("<b>Prowlarr</b>"), "{page}");
    let id = sources(&st)[0].id;
    let dialog = go(&app, get_req(&format!("/settings/indexers/{id}"))).await.1;
    assert!(dialog.contains(&url) && dialog.contains("Inchangé si vide"));
    // Left empty, the key is the saved one, but never for another server.
    assert!(test(&format!("id={id}&url={url}&key=")).await.contains("2 indexeurs"));
    assert!(test(&format!("url={url}&key=")).await.contains("clé API manque"));
    assert!(test(&format!("id={id}&url=http://127.0.0.1:9&key=")).await.contains("saisissez à nouveau la clé"));
    let edit = async |fields: &str| post(&format!("/{id}"), fields).await.0;
    assert_eq!(edit("url=http://127.0.0.1:9&key=").await, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(edit(&format!("name=Cave&url={url}&key=")).await, StatusCode::OK);
    assert!(sources(&st)[0].name == "Cave" && test(&format!("id={id}&url={url}&key=")).await.contains("2 indexeurs"));

    assert_eq!(post(&format!("/{id}/delete"), "").await.0, StatusCode::OK);
    assert!(sources(&st).is_empty() && !home().await.contains("href=\"/search\""));
    assert_eq!(edit(&format!("url={url}&key=k")).await, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(go(&app, get_req(&format!("/settings/indexers/{id}"))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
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
    let url = serve(mock::jackett_app("")).await;
    let test = async |key: &str| {
        go(&app, form("/settings/indexers/test", &format!("kind=jackett&url={url}&key={key}"))).await.1
    };
    assert!(test("x").await.contains("Jackett refuse la clé"));
    assert!(test(JACKETT_KEY).await.contains("2 indexeurs activés"));
    let save = async |to: &str, fields: &str| {
        let r = go(&app, form(&format!("/settings/indexers{to}"), fields)).await;
        assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    };
    save("", &format!("kind=jackett&url={url}&key={JACKETT_KEY}")).await;
    assert!(go(&app, form("/settings/indexers", "kind=other&url=&key=")).await.0.is_client_error());
    let page = go(&app, get_req("/search")).await.1;
    assert!(page.contains("name=\"q\"") && page.contains("/settings?open=indexers#indexers"));

    assert!(!page.contains("name=\"source\""), "only one");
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

    // One more of each.
    let prowlarr = serve(mock::prowlarr_app("", true)).await;
    save("", &format!("kind=prowlarr&url={prowlarr}&key={PROWLARR_KEY}")).await;
    let both = search("q=Hills").await;
    assert!(both.contains("18 résultats") && both.contains("Demo Usenet") && both.contains("Demo Tracker"));
    assert!(search("q=Hills&kind=sabnzbd").await.contains("5 résultats"));
    save("", &format!("kind=jackett&name=Cave&url={}&key={JACKETT_KEY}", serve(mock::jackett_app("")).await)).await;
    let partial = search("q=partial").await;
    assert!(partial.contains("21 résultats") && partial.contains("de Jackett ont échoué : Demo Second"), "{partial}");
    assert!(partial.contains("de Cave ont échoué : Demo Second"));
    let ids: Vec<i64> = sources(&st).iter().map(|s| s.id).collect();
    assert!(ids.len() == 3 && ids[0] < ids[1] && ids[1] < ids[2]);
    // Chosen before the search, only that one is asked; chosen afterwards, it filters.
    assert!(go(&app, get_req("/search")).await.1.contains("<span data-name>Cave</span>"));
    let count = |page: &str, id: i64, n: &str| page.contains(&format!("id=\"found-s{id}\" hx-swap-oob=\"true\">{n}<"));
    let cave = search(&format!("q=partial&source={}", ids[2])).await;
    assert!(cave.contains("3 résultats") && !cave.contains("de Jackett ont échoué"), "{cave}");
    assert!(count(&cave, ids[2], "3") && count(&cave, ids[1], ""));
    let id = item(&partial, "partial.Comic.Tracker.Demo").split('-').next().unwrap().to_string();
    let only = async |rest: &str| go(&app, get_req(&format!("/search/results?search={id}{rest}"))).await.1;
    let two = only(&format!("&source={}&source={}&topic=books", ids[0], ids[1])).await;
    assert!(two.contains("3 résultats") && count(&two, ids[0], "1") && count(&two, ids[2], "1"), "{two}");
    let id = item(&cave, "partial.Comic.Tracker.Demo").split('-').next().unwrap().to_string();
    let beyond = go(&app, get_req(&format!("/search/results?search={id}&source={}", ids[0]))).await.1;
    assert!(beyond.contains("dépasse"), "{beyond}");
    // One of them gone: its error beside the results of the others.
    save(&format!("/{}", ids[2]), "kind=jackett&name=Cave&url=http://127.0.0.1:9&key=k").await;
    let some = search("q=Hills").await;
    assert!(some.contains("18 résultats") && some.contains("Cave est injoignable"), "{some}");

    // A result is only fetched from where it was found: changed or removed since, it is not.
    let item = item(&both, "Hills.Comic.Tracker.Demo");
    let send = async || go(&app, form("/instances/2/send", &format!("item={item}"))).await.0;
    save(&format!("/{}", ids[0]), &format!("kind=jackett&url={url}&key=other")).await;
    assert_eq!(send().await, StatusCode::UNPROCESSABLE_ENTITY);
    save(&format!("/{}", ids[0]), &format!("kind=jackett&name=Renamed&url={url}&key={JACKETT_KEY}")).await;
    assert_eq!(send().await, StatusCode::OK);
    save(&format!("/{}/delete", ids[0]), "").await;
    assert_eq!(send().await, StatusCode::UNPROCESSABLE_ENTITY);
    save(&format!("/{}/delete", ids[1]), "").await;
    assert!(search("q=Hills").await.contains("role=\"alert\""));
}

/// With a type, only those that give it are listed and asked.
#[tokio::test]
async fn each_indexer_says_what_it_gives() {
    let (app, st) = with_mocks(true).await;
    let add = async |kind: &str, url: String, key: &str| {
        let r = go(&app, form("/settings/indexers", &format!("kind={kind}&url={url}&key={key}"))).await;
        assert_eq!(r.0, StatusCode::OK);
    };
    add("prowlarr", serve(mock::prowlarr_app("", true)).await, PROWLARR_KEY).await;
    add("prowlarr", serve(mock::prowlarr_app(".2", false)).await, PROWLARR_KEY).await;
    add("jackett", serve(mock::jackett_app("")).await, JACKETT_KEY).await;
    // Down: it may give both.
    add("prowlarr", "http://127.0.0.1:9".into(), "k").await;
    let page = go(&app, get_req("/search")).await.1;
    let ids: Vec<i64> = sources(&st).iter().map(|s| s.id).collect();
    for (id, kinds) in ids.iter().zip(["qbittorrent sabnzbd ", "sabnzbd ", "qbittorrent ", "qbittorrent sabnzbd "]) {
        assert!(page.contains(&format!("value=\"{id}\" data-kinds=\"{kinds}\"")), "{kinds} in {page}");
    }
    go(&app, form(&format!("/settings/indexers/{}/delete", ids[3]), "")).await;
    let torrents = go(&app, form("/search", "q=Hills&kind=qbittorrent")).await.1;
    assert!(torrents.contains("13 résultats") && !torrents.contains("hint-line"), "{torrents}");
    let nzb = go(&app, form("/search", "q=Hills&kind=sabnzbd")).await.1;
    assert!(nzb.contains("10 résultats") && !nzb.contains("hint-line"), "{nzb}");
}

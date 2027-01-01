//! Settings and actions specific to each piece of software, through the real routes.
use super::*;
use crate::clients::{Limit, Status};

/// Records a reading, once the startup one has passed; it fails because nobody listens at that address.
async fn record(st: &AppState, id: i64, status: Status) {
    let first = async {
        while st.hub.snapshot(id).unwrap().at == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), first).await.unwrap();
    st.hub.record(id, Ok(status));
}

#[tokio::test]
async fn the_disk_size_is_typed_checked_and_drawn() {
    let (app, st) = app(true);
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let fields = |disk: &str| {
        format!("kind=qbittorrent&name=q&base_url=http://127.0.0.1:9&username=u&secret=k&enabled=on&{disk}")
    };
    for bad in [
        "disk=beaucoup&disk_unit=t",
        "disk=0&disk_unit=t",
        "disk=-2&disk_unit=t",
        "disk=1e9&disk_unit=t",
        "disk=NaN&disk_unit=g",
        "disk=inf&disk_unit=g",
    ] {
        let (status, page) = go(form("/instances", &fields(bad))).await;
        assert!(status == StatusCode::UNPROCESSABLE_ENTITY && page.contains("pas une taille de disque"), "{bad}");
    }
    assert_eq!(go(form("/instances", &fields("disk=1%2C5&disk_unit=t"))).await.0, StatusCode::SEE_OTHER);
    let inst = st.store.list().unwrap().remove(0);
    let (id, uri) = (inst.id, format!("/instances/{}", inst.id));
    assert_eq!(inst.disk_bytes, Some(3 << 39));
    let edit = go(get_req(&format!("{uri}/edit"))).await.1;
    assert!(edit.contains(r#"name="disk" value="1,5""#) && edit.contains(r#"<option value="t" selected>To"#));

    // The same block as SABnzbd, with the free space from the reading.
    record(&st, id, Status { free_bytes: Some(3 << 37), ..Default::default() }).await;
    let page = go(get_req(&uri)).await.1;
    assert!(
        page.contains(r#"class="pie""#)
            && page.contains("25\u{202f}%")
            && page.contains("1,50 To")
            && !page.contains("#disk-size")
    );

    // Smaller than the free space: refused on input; already in place, no more pie chart and a link to fix it.
    let (status, page) = go(form(&uri, &fields("disk=100&disk_unit=g"))).await;
    assert!(
        status == StatusCode::UNPROCESSABLE_ENTITY
            && page.contains("inférieure à l")
            && page.contains(r#"value="100""#)
    );
    record(&st, id, Status { free_bytes: Some(4 << 40), ..Default::default() }).await;
    let page = go(get_req(&uri)).await.1;
    assert!(
        !page.contains(r#"class="pie""#) && page.contains("Corriger la taille du disque") && page.contains("4,00 To")
    );
    assert!(go(get_req(&format!("{uri}/edit"))).await.1.contains("inférieure à l"));

    // Cleared: the free space alone, and the link to the setting.
    assert_eq!(go(form(&uri, &fields("disk=&disk_unit=t"))).await.0, StatusCode::SEE_OTHER);
    record(&st, id, Status { free_bytes: Some(4 << 40), ..Default::default() }).await;
    let page = go(get_req(&uri)).await.1;
    assert!(!page.contains(r#"class="pie""#) && page.contains("Indiquer la taille du disque"));
}

/// One instance of each type, served by the fake servers. SABnzbd is 1, qBittorrent is 2.
pub(super) async fn with_mocks(auth_none: bool) -> (Router, AppState) {
    use crate::{
        clients::mock_tests::{mock, serve},
        store::{Kind, NewInstance},
    };
    use std::sync::{Arc, Mutex};
    let (app, st) = app(auth_none);
    let sab = serve(mock::sab_app(Arc::new(Mutex::new(mock::Sab::demo())))).await;
    let qbit = serve(mock::qbit_app(Arc::new(Mutex::new(mock::Qbit::demo())))).await;
    for (kind, name, base_url, username, secret) in [
        (Kind::Sabnzbd, "sab", sab, None, mock::SAB_KEY),
        (Kind::Qbittorrent, "qbit", qbit, Some(mock::QBIT_USER.to_string()), mock::QBIT_PASSWORD),
    ] {
        let id = st
            .store
            .create(NewInstance {
                kind,
                name: name.into(),
                base_url,
                username,
                secret: Some(secret.into()),
                enabled: true,
                disk_bytes: None,
            })
            .unwrap();
        st.hub.upsert(st.store.get(id).unwrap().unwrap());
        while st.hub.snapshot(id).unwrap().at == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    (app, st)
}

#[tokio::test]
async fn a_connection_test_names_the_software_and_its_version() {
    let (app, st) = with_mocks(true).await;
    let test = async |fields: String| body(app.clone().oneshot(form("/instances/test", &fields)).await.unwrap()).await;
    let sab = st.store.get(1).unwrap().unwrap();
    let url = sab.base_url.replace(':', "%3A").replace('/', "%2F");
    let page = test(format!("id=1&kind=sabnzbd&base_url={url}")).await;
    assert!(
        page.contains("#circle-check") && page.contains("Connexion réussie<span class=\"sub\">SABnzbd 5.1.3</span>"),
        "{page}"
    );
    let page = test(format!("kind=sabnzbd&base_url={url}&secret=mauvaise")).await;
    assert!(
        page.contains("#circle-x")
            && page.contains("role=\"alert\"")
            && !page.contains("Connexion réussie")
            && !page.contains("mauvaise"),
        "{page}"
    );

    // Spaces that came with a copy are dropped, as when saving.
    use crate::clients::mock_tests::mock::{QBIT_PASSWORD, QBIT_USER};
    let url = st.store.get(2).unwrap().unwrap().base_url.replace(':', "%3A").replace('/', "%2F");
    let page = test(format!("kind=qbittorrent&base_url={url}&username=+{QBIT_USER}+&secret=+{QBIT_PASSWORD}+")).await;
    assert!(page.contains("Connexion réussie"), "{page}");
}

#[tokio::test]
async fn a_limit_badge_removes_its_limit_and_only_it() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let limits = |id: i64| {
        let s = st.hub.snapshot(id).unwrap().status.unwrap();
        (s.limit != Limit::None, s.up_limit.as_ref().is_some_and(|l| *l != Limit::None))
    };
    for (id, dir) in [(1, "down"), (2, "down"), (2, "up")] {
        go(form(&format!("/instances/{id}/limit"), &format!("dir={dir}&speed=10"))).await;
        go(form(
            &format!("/instances/{id}/limit"),
            &format!("dir={}&speed=5", if dir == "up" { "down" } else { "up" }),
        ))
        .await;
    }
    assert_eq!((limits(1).0, limits(2)), (true, (true, true)));
    for page in ["/", "/instances/2", "/fragments/stats/2"] {
        let html = go(get_req(page)).await.1;
        for cross in ["unlimit-2-down", "unlimit-2-up"] {
            assert!(html.contains(cross) && html.contains("limit-badge"), "{page} {cross}");
        }
    }
    let remove =
        async |id: i64, dir: &str| go(form(&format!("/instances/{id}/limit"), &format!("dir={dir}&remove=1"))).await;
    assert_eq!(remove(2, "up").await, (StatusCode::OK, "Limite retirée".into()));
    assert_eq!(limits(2), (true, false), "the other limit stays");
    assert_eq!(remove(2, "down").await, (StatusCode::OK, "Limite retirée".into()));
    assert_eq!(remove(1, "down").await, (StatusCode::OK, "Limite retirée".into()));
    assert_eq!((limits(1).0, limits(2)), (false, (false, false)));
    let html = go(get_req("/")).await.1;
    assert!(!html.contains("limit-badge") && !html.contains("data-unlimit"));

    // An instance that no longer answers: the badge stays, and the error is told.
    use crate::store::{Kind, NewInstance};
    let id = st
        .store
        .create(NewInstance {
            kind: Kind::Sabnzbd,
            name: "loin".into(),
            base_url: "http://127.0.0.1:9".into(),
            username: None,
            secret: Some("k".into()),
            enabled: true,
            disk_bytes: None,
        })
        .unwrap();
    st.hub.upsert(st.store.get(id).unwrap().unwrap());
    while st.hub.snapshot(id).unwrap().last_error.is_none() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    st.hub.record(id, Ok(Status { limit: Limit::Bps(1_000_000), version: "5.1.0".into(), ..Default::default() }));
    let (status, text) = remove(id, "down").await;
    assert!(status == StatusCode::UNPROCESSABLE_ENTITY && text.contains("injoignable"), "{text}");
    assert!(go(get_req("/")).await.1.contains(&format!("unlimit-{id}-down")));
}

#[tokio::test]
async fn the_alternative_limits_are_switched_and_the_usual_ones_kept() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let switch = async |id: i64, fields: &str| go(form(&format!("/instances/{id}/limits/alternative"), fields)).await.1;
    let limits = || {
        let s = st.hub.snapshot(2).unwrap().status.unwrap();
        (s.alt_limits, s.limit.clone())
    };
    go(form("/instances/2/limit", "dir=down&speed=10")).await;
    let usual = limits();
    assert_eq!(usual.0, Some(false));
    let page = go(get_req("/instances/2")).await.1;
    assert!(page.contains(r#"id="alt-limits""#) && !page.contains("alt-limits-on"));

    // Asked twice, it stays: qBittorrent only knows how to switch.
    for _ in 0..2 {
        let stats = switch(2, "on=1").await;
        assert!(stats.contains("Les limites affichées et réglées ici sont les alternatives"), "{stats}");
        assert_eq!(limits(), (Some(true), Limit::Bps(2_000_000)));
    }
    for _ in 0..2 {
        assert!(!switch(2, "").await.contains("alt-limits-on"));
        assert_eq!(limits(), usual, "the usual limit is as it was");
    }
    // Their values are set without putting them in force, and shown under the switch.
    let values = "/instances/2/limits/alternative/values";
    let dialog = go(get_req(values)).await.1;
    assert!(dialog.contains(r#"value="1,907""#) || dialog.contains(r#"value="1,9073""#), "{dialog}");
    assert_eq!(go(form(values, "down=3&up=")).await, (StatusCode::OK, "Limites alternatives enregistrées".into()));
    assert_eq!(limits(), usual, "the usual limits stay in force");
    let pair = || st.hub.snapshot(2).unwrap().status.unwrap().alt_pair.clone();
    assert_eq!(pair(), Some((Limit::Bps(3 * 1024 * 1024), Limit::None)));
    assert!(go(get_req("/instances/2")).await.1.contains("3,00 Mo/s"));
    // Saved as it was shown, a limit does not drift.
    for _ in 0..3 {
        go(form(values, "down=0,0098&up=1,2343")).await;
        assert_eq!(pair(), Some((Limit::Bps(10 * 1024), Limit::Bps(1264 * 1024))));
    }
    let wrong = go(form(values, "down=fast&up=1")).await;
    assert!(wrong.0 == StatusCode::UNPROCESSABLE_ENTITY && wrong.1.contains("fast"), "{wrong:?}");
    assert_eq!(go(get_req("/instances/1/limits/alternative/values")).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    // SABnzbd has a single limit.
    assert!(!go(get_req("/instances/1")).await.1.contains("alt-limits"));
    assert!(switch(1, "on=1").await.contains("Action inconnue"));
}

#[tokio::test]
async fn the_warnings_of_sabnzbd_are_read_and_cleared() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    assert!(go(get_req("/")).await.1.contains(r#"data-why="3 avertissements""#));
    assert!(go(get_req("/instances/1")).await.1.contains(r#"id="warnings-1""#));
    let list = go(get_req("/instances/1/warnings")).await.1;
    let at = |text: &str| list.find(text).unwrap_or_else(|| panic!("{text}: {list}"));
    assert!(at("Disk error") < at("URL Fetching failed: indexer.example<"), "most recent first");
    assert!(!list.contains("PERSONALKEY") && !list.contains("Traceback"));

    assert_eq!(go(form("/instances/1/warnings", "")).await, (StatusCode::OK, "Avertissements effacés".into()));
    assert_eq!(st.hub.snapshot(1).unwrap().status.unwrap().warnings, Some(0));
    assert!(go(get_req("/instances/1/warnings")).await.1.contains("Plus aucun avertissement"));
    for page in ["/", "/instances/1"] {
        let html = go(get_req(page)).await.1;
        assert!(!html.contains("avertissement") && !html.contains(r#"id="warnings-1""#), "{page}");
    }
    // qBittorrent keeps no such list.
    assert_eq!(go(get_req("/instances/2/warnings")).await.0, StatusCode::UNPROCESSABLE_ENTITY);
}

/// First target of a page button: `data-delete="…"`.
fn targets(page: &str, button: &str) -> Vec<String> {
    page.split(&format!("{button}=\"")).skip(1).map(|s| s.split('"').next().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_torrent_is_deleted_alone_and_its_data_only_on_demand() {
    let (app, _) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let hashes = targets(&go(get_req("/instances/2?show=seeding")).await.1, "data-delete");
    assert!(hashes.len() == 12);
    let delete = async |fields: String| go(form("/instances/2/downloads/delete", &fields)).await;
    let is = |got: (StatusCode, String), status: StatusCode, text: &str| {
        assert!(got.0 == status && got.1.contains(text), "{got:?}")
    };
    // Missing, empty or unreadable: the files stay.
    for (i, data) in ["", "&data=", "&data=1", "&data=on", "&data=TRUE"].into_iter().enumerate() {
        is(delete(format!("item={}{data}", hashes[i])).await, StatusCode::OK, "Torrent supprimé");
    }
    is(delete(format!("item={}&data=true", hashes[5])).await, StatusCode::OK, "Torrent et données supprimés");
    is(
        delete(format!("item={}", hashes[0])).await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "n&#39;existe plus".replace("&#39;", "'").as_str(),
    );
    for bad in ["item=all&data=true".to_string(), "data=true".into(), format!("item={}%7C{}", hashes[6], hashes[7])] {
        is(delete(bad).await, StatusCode::UNPROCESSABLE_ENTITY, "invalide");
    }
    let left = go(get_req("/instances/2?show=seeding")).await.1;
    assert_eq!(targets(&left, "data-delete"), hashes[6..]);
    // In the queue too, and the reading follows at once.
    let queued = targets(&go(get_req("/instances/2")).await.1, "data-delete");
    is(delete(format!("item={}", queued[0])).await, StatusCode::OK, "supprimé");
    assert!(!go(get_req("/instances/2")).await.1.contains(&queued[0]));
    assert!(!go(get_req("/instances/2")).await.1.contains("clear-"), "nothing to empty a qBittorrent queue");
    for uri in ["queue/clear", "downloads/delete"] {
        is(
            go(form(&format!("/instances/2/{uri}"), "items=SABnzbd_nzo_a&item=all")).await,
            StatusCode::UNPROCESSABLE_ENTITY,
            "",
        );
    }
}

#[tokio::test]
async fn a_torrent_is_checked_again_and_its_trackers_contacted() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let post = async |inst: i64, what: &str, item: &str| {
        go(form(&format!("/instances/{inst}/torrents/{what}"), &format!("item={item}"))).await
    };
    let refused = |got: (StatusCode, String), text: &str| {
        assert!(got.0 == StatusCode::UNPROCESSABLE_ENTITY && got.1.contains(text), "{got:?}")
    };
    let status = |id: &str| st.hub.snapshot(2).unwrap().status.unwrap().item(id).unwrap().status.clone();
    let page = go(get_req("/instances/2")).await.1;
    let all = targets(&page, "data-recheck");
    let read = st.hub.snapshot(2).unwrap().status.unwrap();
    let paused = read.queue.iter().find(|q| q.paused).unwrap().id.clone();
    assert!(all.len() == read.queue.len() + read.complete.len() && all.contains(&paused));
    assert!(targets(&page, "data-retry").is_empty(), "the trackers are contacted from their dialog only");
    let running = read.queue.iter().find(|q| !q.paused).unwrap().id.clone();

    // Complete or paused, the list shows the check at once.
    for (id, state) in [(&read.complete[0].id, "checkingUP"), (&paused, "checkingDL")] {
        assert_eq!(post(2, "recheck", id).await, (StatusCode::OK, "Vérification lancée".into()));
        assert_eq!(status(id), state);
    }
    assert_eq!(post(2, "trackers", &running).await, (StatusCode::OK, "Demande envoyée aux trackers".into()));

    // qBittorrent answers "success" in each of these cases.
    let stopped = read.complete[1].id.clone();
    go(form("/instances/2/queue", &format!("item={stopped}&action=pause"))).await;
    refused(post(2, "trackers", &stopped).await, "en pause");
    for what in ["recheck", "trackers"] {
        refused(post(2, what, &"0".repeat(40)).await, "n'existe plus");
        for bad in ["all", "", &format!("{}%7C{}", all[0], all[1])] {
            refused(post(2, what, bad).await, "invalide");
        }
        refused(post(1, what, "SABnzbd_nzo_a").await, "Action inconnue");
    }
    assert!(targets(&go(get_req("/instances/1")).await.1, "data-recheck").is_empty());

    // What the trackers say, without the key, and no button to contact them when paused.
    let dialog =
        async |inst: i64, id: &str| go(get_req(&format!("/instances/{inst}/torrents/trackers?item={id}"))).await;
    let (status, shown) = dialog(2, &running).await;
    assert!(status == StatusCode::OK && shown.contains("Unknown passkey …, see private.example"), "{shown}");
    assert!(shown.contains("Sources : 12, pairs : 3") && shown.contains("Recontacter") && !shown.contains("KEY"));
    assert!(!dialog(2, &stopped).await.1.contains("Recontacter"));
    refused(dialog(2, &"0".repeat(40)).await, "n'existe plus");
    refused(dialog(2, "all").await, "invalide");
    refused(dialog(1, "SABnzbd_nzo_a").await, "Action inconnue");
}

#[tokio::test]
async fn the_category_of_a_download_is_changed() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let refused = |got: (StatusCode, String), text: &str| {
        assert!(got.0 == StatusCode::UNPROCESSABLE_ENTITY && got.1.contains(text), "{got:?}")
    };
    for (inst, gone) in [(1, "n'est plus dans la file"), (2, "n'existe plus")] {
        let url = format!("/instances/{inst}/category");
        let read = || st.hub.snapshot(inst).unwrap().status.unwrap();
        let first = read().queue.iter().find(|q| q.category.is_some()).unwrap().clone();
        let (id, was) = (first.id.as_str(), first.category.as_deref().unwrap());
        assert!(go(get_req(&format!("/instances/{inst}"))).await.1.contains(&format!("{url}?item={id}")));
        let dialog = go(get_req(&format!("{url}?item={id}"))).await.1;
        assert!(dialog.contains(&format!("<option selected>{was}</option>")), "{dialog}");

        let other = if was == "music" { "tv" } else { "music" };
        for (wanted, shown) in [(other, Some(other)), ("", None), ("", None), (was, Some(was))] {
            let sent = go(form(&url, &format!("item={id}&category={wanted}"))).await;
            assert_eq!(sent, (StatusCode::OK, "Catégorie modifiée".into()));
            assert_eq!(read().item(id).unwrap().category.as_deref(), shown);
        }
        refused(go(form(&url, &format!("item={id}&category=nowhere"))).await, "Catégorie inconnue");
        for bad in ["absent", "all", ""] {
            refused(go(form(&url, &format!("item={bad}&category=tv"))).await, gone);
            refused(go(get_req(&format!("{url}?item={bad}"))).await, gone);
        }
    }
}

#[tokio::test]
async fn complete_torrents_are_listed_and_an_action_keeps_the_filter() {
    let (app, st) = with_mocks(true).await;
    let page = async |req: Request<Body>| body(app.clone().oneshot(req).await.unwrap()).await;
    let shown = async |show: &str| targets(&page(get_req(&format!("/instances/2?show={show}"))).await, "data-delete");
    let status = st.hub.snapshot(2).unwrap().status.unwrap();
    let ids = |list: &[crate::clients::QueueItem]| list.iter().map(|q| q.id.clone()).collect::<Vec<_>>();
    let stopped = |list: &[crate::clients::QueueItem], paused: bool| {
        ids(&list.iter().filter(|q| q.paused == paused).cloned().collect::<Vec<_>>())
    };
    assert!(status.queue.len() == status.queue_count as usize && status.complete.len() == 12);
    let (left, complete) = (stopped(&status.queue, false), stopped(&status.complete, false));
    let paused = [stopped(&status.queue, true), stopped(&status.complete, true)].concat();
    assert!(!paused.is_empty());
    assert_eq!(shown("downloading").await, left);
    assert_eq!(shown("seeding").await, complete);
    assert_eq!(shown("paused").await, paused);
    assert_eq!(shown("all").await, [left, complete.clone(), paused].concat());

    let html = page(get_req("/instances/2")).await;
    assert!(html.contains("</svg>Torrents <span") && html.contains(r##"hx-include="#queue [data-shown]""##));
    assert_eq!(html.matches(r#"id="rank-"#).count(), status.queue.len(), "no priority once complete");
    let sab = page(get_req("/instances/1?show=seeding")).await;
    assert!(sab.contains("</svg>File d&#39;attente</h2>") || sab.contains("</svg>File d'attente</h2>"));
    assert!(!sab.contains("data-shown") && !targets(&sab, "data-delete").is_empty());

    assert_eq!(targets(&page(get_req("/instances/2?show=seeding&page=abc")).await, "data-delete"), complete);
    // Nothing known of the instance for a moment: the filter is not forgotten.
    st.hub.record(2, Ok(Default::default()));
    let empty = page(get_req("/instances/2?show=seeding")).await;
    assert!(empty.contains("Aucun torrent") && empty.contains(r#"name="show" value="seeding" data-shown"#));
    st.hub.record(2, Ok((*status).clone()));

    // Paused, it leaves the list it was in for that of the paused ones.
    let after =
        page(form("/instances/2/queue", &format!("item={}&action=pause&show=seeding&page=1", complete[0]))).await;
    assert_eq!(targets(&after, "data-delete"), complete[1..]);
    assert!(shown("paused").await.contains(&complete[0]) && !after.contains("data-flash"));
}

#[tokio::test]
async fn an_action_keeps_the_filters_of_the_columns() {
    let (app, st) = with_mocks(true).await;
    let page = async |req: Request<Body>| body(app.clone().oneshot(req).await.unwrap()).await;
    let status = st.hub.snapshot(2).unwrap().status.unwrap();
    let movies = |q: &&crate::clients::QueueItem| q.category.as_deref() == Some("movies");
    let want: Vec<_> = status.queue.iter().chain(&status.complete).filter(movies).map(|q| q.id.clone()).collect();
    let html = page(get_req("/instances/2?cat=%3Dmovies")).await;
    let sorted = |html: &str| {
        let mut ids = targets(html, "data-delete");
        ids.sort();
        ids
    };
    assert!(
        want.len() > 1
            && sorted(&html) == {
                let mut w = want.clone();
                w.sort();
                w
            }
    );
    assert!(html.contains(r#"id="unfilter""#) && html.contains("Catégorie : movies"));
    let after = page(form("/instances/2/queue", &format!("item={}&action=pause&cat=%3Dmovies&q=", want[0]))).await;
    assert_eq!(sorted(&after), sorted(&html));
    // Two of the same column: the torrents of both, each choice with its own cross.
    let two = page(get_req("/instances/2?cat=%3Dmovies%2C%3Dtv")).await;
    assert!(sorted(&two).len() > want.len() && want.iter().all(|id| two.contains(&format!(r#"data-delete="{id}""#))));
    assert!(two.contains("Catégorie : movies") && two.contains("Catégorie : tv"));
    // What is typed is text, in the field and in the addresses.
    let odd = page(get_req("/instances/2?q=%22%3E%3Codd%3E")).await;
    assert!(odd.contains("Aucun torrent") && odd.contains("%22%3E%3Codd%3E") && !odd.contains("<odd>"));
}

#[tokio::test]
async fn ticked_torrents_are_deleted_together_and_no_others() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let shown = async || targets(&go(get_req("/instances/2")).await.1, "data-pick");
    let clear = async |ids: &[&str]| go(form("/instances/2/queue/clear", &format!("items={}", ids.join("%2C")))).await;
    let before = shown().await;
    assert_eq!(before, targets(&go(get_req("/instances/2")).await.1, "data-delete"), "one box per row");
    let (ok, refused) = (StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY);
    let last = before.last().unwrap();
    assert_eq!(clear(&[&before[0], last]).await, (ok, "2 torrents supprimés".into()));
    assert_eq!(shown().await, before[1..before.len() - 1]);
    // One of them went in the meantime: the others are deleted all the same.
    assert_eq!(clear(&[&before[0], &before[1]]).await, (ok, "1 torrent supprimé".into()));
    assert_eq!(clear(&[&before[0]]).await, (refused, "Ces torrents n'existent plus dans qBittorrent".into()));
    for bad in [&["all"][..], &[""], &[&before[2], "all"], &[&format!("{}|{}", before[2], before[3])]] {
        assert_eq!(clear(bad).await, (refused, "Identifiant de téléchargement invalide".into()));
    }
    assert_eq!(shown().await, before[2..before.len() - 1]);
    assert_eq!(st.hub.snapshot(2).unwrap().status.unwrap().item(&before[0]).map(|q| &q.id), None);
}

#[tokio::test]
async fn the_sabnzbd_queue_is_deleted_one_by_one_or_whole() {
    let (app, st) = with_mocks(true).await;
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    let queue = async || targets(&go(get_req("/instances/1")).await.1, "data-delete");
    let (ok, refused) = (StatusCode::OK, StatusCode::UNPROCESSABLE_ENTITY);
    let before = queue().await;
    assert_eq!(before.len(), 7);
    let delete = async |fields: String| go(form("/instances/1/downloads/delete", &fields)).await;
    assert_eq!(delete(format!("item={}", before[0])).await, (ok, "Téléchargement supprimé".into()));
    assert_eq!(
        delete(format!("item={}&data=true", before[1])).await,
        (ok, "Téléchargement et fichiers supprimés".into())
    );
    assert_eq!(
        delete(format!("item={}", before[0])).await,
        (refused, "Ce téléchargement n'est plus dans la file".into())
    );
    for bad in ["item=all&data=true".to_string(), "data=true".into(), format!("item={}%2C{}", before[2], before[3])] {
        assert_eq!(delete(bad).await, (refused, "Identifiant de téléchargement invalide".into()));
    }
    assert_eq!(queue().await, before[2..]);

    let open =
        async || serde_json::from_str::<serde_json::Value>(&go(get_req("/instances/1/queue/ids")).await.1).unwrap();
    let clear = async |seen: &serde_json::Value| {
        let ids: Vec<_> = seen["ids"].as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
        go(form("/instances/1/queue/clear", &format!("items={}", ids.join("%2C")))).await
    };
    let add = async |name: &str| {
        assert_eq!(go(form("/instances/1/add", &format!("link=https%3A%2F%2Fi.example%2F{name}.nzb"))).await.0, ok)
    };
    let seen = open().await;
    assert_eq!(seen["count"], "5 téléchargements");
    add("Demo.Radarr").await;
    assert_eq!(clear(&seen).await, (ok, "5 téléchargements supprimés".into()));
    let names =
        async || st.hub.snapshot(1).unwrap().status.unwrap().queue.iter().map(|q| q.name.clone()).collect::<Vec<_>>();
    assert_eq!(names().await, ["Demo.Radarr.nzb"], "added after the dialog was opened");
    assert_eq!(clear(&seen).await, (refused, "Ces téléchargements ne sont plus dans la file".into()));

    // Emptied: the button goes away with the last one.
    assert!(go(get_req("/instances/1")).await.1.contains("data-clear="));
    assert_eq!(delete(format!("item={}", queue().await[0])).await.0, ok);
    let page = go(get_req("/instances/1")).await.1;
    assert!(page.contains("Rien en file") && !page.contains("data-clear="));

    // The history, and only that of SABnzbd.
    let history = async || go(get_req("/instances/1/history")).await.1;
    assert!(history().await.contains("<tbody>"));
    assert_eq!(go(form("/instances/1/history/clear", "")).await, (ok, "Historique vidé".into()));
    assert!(history().await.contains("Aucun téléchargement terminé"), "{}", history().await);

    add("Demo.Sonarr").await;
    add("Demo.stuck").await;
    assert_eq!(clear(&open().await).await, (refused, "Supprimés : 1, encore dans la file : 1".into()));
    assert_eq!(names().await, ["Demo.stuck.nzb"]);
    for bad in ["items=all", "items=", "", "items=SABnzbd_nzo_a%2Call"] {
        assert_eq!(
            go(form("/instances/1/queue/clear", bad)).await,
            (refused, "Identifiant de téléchargement invalide".into())
        );
    }
}

#[tokio::test]
async fn a_failed_download_is_retried_from_the_history() {
    let (app, _) = with_mocks(true).await;
    let history = async || body(app.clone().oneshot(get_req("/instances/1/history?per=50")).await.unwrap()).await;
    let page = history().await;
    let ids = targets(&page, "data-retry");
    // One button per failure, the reason stays written.
    assert!(
        ids.len() > 5
            && ids.len() == page.matches(r#"badge bad"#).count()
            && page.matches("Repair failed").count() == ids.len()
    );
    let mut seen = [0, 0];
    for id in &ids {
        let r = app.clone().oneshot(form("/instances/1/retry", &format!("item={id}"))).await.unwrap();
        let (ok, text) = (r.status() == StatusCode::OK, body(r).await);
        assert_eq!(text, if ok { "Téléchargement relancé" } else { "SABnzbd ne peut plus relancer ce téléchargement" });
        assert_eq!(targets(&history().await, "data-retry").contains(id), !ok);
        seen[usize::from(ok)] += 1;
    }
    assert!(seen[0] > 0 && seen[1] > 0);
    let r =
        app.clone().oneshot(form("/instances/2/retry", "item=0123456789012345678901234567890123456789")).await.unwrap();
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_viewer_sees_neither_delete_nor_retry() {
    use super::{
        roles::{HASH, session},
        send,
    };
    use crate::authz::{Access, Role};
    let (app, st) = with_mocks(false).await;
    for (role, buttons) in [(Role::Viewer, false), (Role::InstanceAdmin, true)] {
        st.store.create_user(role.code(), HASH, &Access { role, instances: [1, 2].into() }).unwrap();
        for (uri, button) in [("/instances/1/history?per=50", "data-retry="), ("/instances/2", "data-delete=")] {
            let page = body(send(&app, get_req(uri), &session(&st, role)).await).await;
            assert!(page.contains("Demo.") && page.contains(button) == buttons, "{role:?} {button}");
        }
        let page = body(send(&app, get_req("/instances/1"), &session(&st, role)).await).await;
        for button in ["data-delete=", "data-clear=", "clear-dialog"] {
            assert!(page.contains("Demo.") && page.contains(button) == buttons, "{role:?} {button}");
        }
    }
}

/// In-memory log, at the most verbose level.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const NZB: &str = r#"<?xml version="1.0"?><nzb><file subject="MYSECRET"></file></nzb>"#;

/// The form the page sends for one file.
fn upload(id: i64, fields: &[(&str, &str)], name: &str, data: &[u8]) -> Request<Body> {
    let mut text = String::new();
    for (key, value) in fields {
        text += &format!("--limite\r\ncontent-disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n");
    }
    text += &format!(
        "--limite\r\ncontent-disposition: form-data; name=\"file\"; filename=\"{name}\"\r\ncontent-type: application/octet-stream\r\n\r\n"
    );
    let body = [text.as_bytes(), data, b"\r\n--limite--\r\n"].concat();
    let mut req = form(&format!("/instances/{id}/add-file"), "");
    req.headers_mut().insert("content-type", "multipart/form-data; boundary=limite".parse().unwrap());
    *req.body_mut() = Body::from(body);
    req
}

#[tokio::test]
async fn files_are_sent_one_by_one_and_each_gets_its_answer() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber =
        tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(move || writer.clone()).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("log open");

    let (app, st) = with_mocks(true).await;
    let send = async |id: i64, fields: &[(&str, &str)], name: &str, data: &[u8]| {
        let r = app.clone().oneshot(upload(id, fields, name, data)).await.unwrap();
        (r.status(), body(r).await)
    };
    let torrent = b"d8:announce33:https://t.example/MYSECRET/announ4:infod4:name11:Demo.DragIn6:lengthi1eee";
    let ok = |text: &str| (StatusCode::OK, text.to_string());
    assert_eq!(
        send(2, &[("category", "movies"), ("sent", "0")], "a.torrent", torrent).await,
        ok("1 fichier envoyé à qbit")
    );
    // Three files, the second one refused: the count holds only those accepted.
    assert_eq!(
        send(1, &[("category", "tv"), ("sent", "0"), ("more", "1")], "folder/Demo.One.nzb", NZB.as_bytes()).await,
        ok("1 fichier envoyé à sab")
    );
    let (status, text) = send(1, &[("sent", "1"), ("more", "1")], "Demo.Page.nzb", b"<html>MYSECRET</html>").await;
    assert_eq!((status, text.as_str()), (StatusCode::UNPROCESSABLE_ENTITY, "Ce fichier n'est pas un NZB"));
    assert_eq!(
        send(1, &[("password", "MYSECRET"), ("sent", "1")], "Demo.Two.nzb", NZB.as_bytes()).await,
        ok("2 fichiers envoyés à sab")
    );
    for (id, name, category) in [(2, "Demo.DragIn", "movies"), (1, "Demo.One", "tv"), (1, "Demo.Two", "")] {
        let queue = &st.hub.snapshot(id).unwrap().status.unwrap().queue;
        assert!(queue.iter().any(|q| q.name == name && q.category.as_deref().unwrap_or("") == category), "{name}");
    }

    let heavy = vec![b' '; (10 << 20) + 1];
    let heavier = vec![b' '; (50 << 20) + (80 << 10)];
    for (id, fields, name, data, why) in [
        (2, &[][..], "a.nzb", &torrent[..], ".torrent est attendu"),
        (1, &[], "a.torrent", torrent, ".nzb ou .nzb.gz est attendu"),
        (2, &[], "a.torrent", b"", "Fichier vide"),
        (1, &[], "", NZB.as_bytes(), "est attendu"),
        (2, &[], "a.torrent", &heavy, "Fichier trop gros : 10,0 Mo au plus"),
        (1, &[], "a.nzb", &heavier, "Fichier trop gros : 50,0 Mo au plus"),
        (2, &[], "b.torrent", torrent, "déjà présent"),
        (1, &[], "Demo.One.nzb", NZB.as_bytes(), "Duplicate NZB"),
        (1, &[("category", "made-up")], "c.nzb", NZB.as_bytes(), "Catégorie inconnue"),
        (2, &[("password", "MYSECRET")], "c.torrent", torrent, "Action inconnue"),
    ] {
        let (status, text) = send(id, fields, name, data).await;
        assert!(
            status == StatusCode::UNPROCESSABLE_ENTITY && text.contains(why) && !text.contains("MYSECRET"),
            "{name} : {text}"
        );
    }
    // Same origin check as for a link.
    let mut foreign = upload(1, &[], "d.nzb", NZB.as_bytes());
    foreign.headers_mut().insert("origin", "https://evil.example".parse().unwrap());
    assert_eq!(app.clone().oneshot(foreign).await.unwrap().status(), StatusCode::FORBIDDEN);

    let written = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(written.contains("log open") && !written.contains("MYSECRET"));
}

#[tokio::test]
async fn links_go_to_the_right_instance_and_nowhere_else() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber =
        tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(move || writer.clone()).finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("log open");

    let (app, st) = with_mocks(true).await;
    let add = async |id: i64, link: &str, category: &str| {
        let fields = reqwest::Url::parse_with_params("http://x/", [("link", link), ("category", category)]).unwrap();
        let r = app.clone().oneshot(form(&format!("/instances/{id}/add"), fields.query().unwrap())).await.unwrap();
        (r.status(), body(r).await)
    };
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Demo.Magnet&tr=https://t.example/MYSECRET/announce";
    for (id, link, category, name, instance) in [
        (2, magnet, "movies", "Demo.Magnet", "qbit"),
        (2, "https://t.example/Demo.File.torrent?passkey=MYSECRET", "", "Demo.File.torrent", "qbit"),
        (1, "https://i.example/Demo.File.nzb?apikey=MYSECRET", "tv", "Demo.File.nzb", "sab"),
    ] {
        assert_eq!(add(id, link, category).await, (StatusCode::OK, format!("Lien envoyé à {instance}")));
        let queue = &st.hub.snapshot(id).unwrap().status.unwrap().queue;
        assert!(
            queue.iter().any(|q| q.name == name && q.category.as_deref().unwrap_or("") == category),
            "visible in the queue without waiting"
        );
    }
    // Refusal: clear, and without repeating the link.
    for (id, link, category, why) in [
        (1, magnet, "", "pas dans SABnzbd"),
        (2, magnet, "", "déjà présent"),
        (2, "https://t.example/refused.torrent?passkey=MYSECRET", "", "a refusé"),
        (1, "https://i.example/refused.nzb?apikey=MYSECRET", "", "a refusé"),
        (1, "https://i.example/MYSECRET.nzb\nhttps://i.example/b.nzb", "", "Lien invalide"),
        (1, "https://i.example/MYSECRET.nzb", "made-up", "Catégorie inconnue"),
        (2, "", "", "Lien manquant"),
    ] {
        let (status, text) = add(id, link, category).await;
        assert!(
            status == StatusCode::UNPROCESSABLE_ENTITY
                && text.contains(why)
                && !text.contains("MYSECRET")
                && !text.contains("example"),
            "{text}"
        );
    }
    let sab = st.store.get(1).unwrap().unwrap();
    let gone = crate::store::NewInstance {
        kind: sab.kind,
        name: sab.name,
        base_url: "http://127.0.0.1:9".into(),
        username: None,
        secret: Some("k".into()),
        enabled: true,
        disk_bytes: None,
    };
    st.store.update(1, gone).unwrap();
    let (status, text) = add(1, "https://i.example/a.nzb?apikey=MYSECRET", "").await;
    assert!(
        status == StatusCode::UNPROCESSABLE_ENTITY && text.contains("injoignable") && !text.contains("MYSECRET"),
        "{text}"
    );

    let written = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(written.contains("log open") && !written.contains("MYSECRET"));
}

#[tokio::test]
async fn the_add_button_offers_only_what_can_be_added() {
    let (app, st) = with_mocks(true).await;
    let choices = async |uri: &str| targets(&body(app.clone().oneshot(get_req(uri)).await.unwrap()).await, "data-add");
    assert_eq!(choices("/").await, ["qbittorrent", "sabnzbd"]);
    assert_eq!(
        (choices("/instances/1").await, choices("/instances/2").await),
        (vec!["sabnzbd".to_string()], vec!["qbittorrent".to_string()])
    );
    let r = app.clone().oneshot(get_req("/instances/2/categories")).await.unwrap();
    assert!(body(r).await.starts_with(r#"["archives","documentaries""#));
    // qBittorrent disabled: only one choice is left, which the button opens directly.
    let q = st.store.get(2).unwrap().unwrap();
    st.store
        .update(
            2,
            crate::store::NewInstance {
                kind: q.kind,
                name: q.name,
                base_url: q.base_url,
                username: q.username,
                secret: None,
                enabled: false,
                disk_bytes: None,
            },
        )
        .unwrap();
    assert_eq!(choices("/").await, ["sabnzbd"]);
    assert!(choices("/instances/2").await.is_empty());
}

/// The host says where a download comes from; the rest of the address often holds a personal key.
#[tokio::test]
async fn a_download_shows_the_host_it_comes_from_and_never_its_key() {
    let (app, _) = with_mocks(true).await;
    let page = async |uri: &str| body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
    for (uri, host) in [
        ("/instances/2", "tracker.example"),
        ("/instances/2?show=seeding", "tracker.example"),
        ("/instances/1/history?per=50", "indexer.example"),
    ] {
        let html = page(uri).await;
        assert!(html.contains(&format!(r#"<span class="sub source">{host}</span>"#)), "{uri}: {html}");
        assert!(!html.contains("PERSONALKEY") && !html.contains("announce"), "{uri}");
    }
}

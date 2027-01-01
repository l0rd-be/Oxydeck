//! The real clients against the fake servers of `examples/mock.rs`: if they stop understanding each other, it shows here.
use std::sync::{Arc, Mutex};

use super::{Client, ItemAction, Level, Limit, Priority, QueueItem};
use crate::store::{Instance, Kind};

#[path = "../../examples/mock.rs"]
#[allow(dead_code)]
pub mod mock;

pub async fn serve(app: axum::Router) -> String {
    let port = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", port.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(port, app).await });
    url
}

/// Left to download, the whole queue included.
fn left(s: &super::Status) -> u64 {
    s.queue.iter().map(|q| q.left_bytes).sum()
}

fn client(kind: Kind, base_url: &str, username: &str, secret: &str) -> Client {
    let (username, secret) = (Some(username.to_string()), secret.to_string());
    let inst = Instance {
        id: 1,
        kind,
        name: "demo".into(),
        base_url: base_url.into(),
        username,
        secret,
        enabled: true,
        disk_bytes: None,
    };
    Client::new(&inst, super::http())
}

async fn act(c: &Client, item: &QueueItem, action: &str) -> Vec<QueueItem> {
    c.act_on(&item.id, ItemAction::parse(action).unwrap()).await.unwrap();
    c.status().await.unwrap().queue
}

fn place(queue: &[QueueItem], item: &QueueItem) -> usize {
    queue.iter().position(|q| q.id == item.id).unwrap()
}

#[tokio::test]
async fn fake_sabnzbd_queue_obeys_item_by_item() {
    let _fr = crate::i18n::french();
    let sab = Arc::new(Mutex::new(mock::Sab::demo()));
    let c = client(Kind::Sabnzbd, &serve(mock::sab_app(sab.clone())).await, "", mock::SAB_KEY);
    let queue = c.status().await.unwrap().queue;
    let levels: Vec<_> = queue.iter().map(|q| q.priority).collect();
    assert_eq!(
        (levels[0], levels[1], levels[6]),
        (Priority::Level(Level::High), Priority::Level(Level::Normal), Priority::Level(Level::Low))
    );

    // Only one is paused: the others carry on.
    let after = act(&c, &queue[1], "pause").await;
    assert!(after[1].paused && !after[0].paused && !c.status().await.unwrap().paused);
    assert!(!act(&c, &queue[1], "resume").await[1].paused);

    // The priority sorts the download into place, and restarts the one that was paused.
    assert!(queue[3].paused);
    let after = act(&c, &queue[3], "force").await;
    assert_eq!(
        (place(&after, &queue[3]), after[0].priority, after[0].paused),
        (0, Priority::Level(Level::Force), false)
    );
    assert_eq!(place(&act(&c, &queue[3], "high").await, &queue[3]), 1, "behind the one that already had this priority");
    assert_eq!(place(&act(&c, &queue[3], "low").await, &queue[3]), 6);
    assert_eq!(act(&c, &queue[3], "normal").await[5].id, queue[3].id);
    let gone = c.act_on("SABnzbd_nzo_absent", ItemAction::Level(Level::High)).await.unwrap_err();
    assert!(gone.to_string().contains("plus dans la file"));
}

#[tokio::test]
async fn readings_and_actions_share_one_session() {
    use crate::{hub::Hub, store::Instance};
    let signed_in = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = signed_in.clone();
    let app = mock::qbit_app(Arc::new(Mutex::new(mock::Qbit::demo()))).layer(axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            if req.uri().path().ends_with("/auth/login") {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            next.run(req)
        },
    ));
    let inst = Instance {
        id: 1,
        kind: Kind::Qbittorrent,
        name: "qbit".into(),
        base_url: serve(app).await,
        username: Some(mock::QBIT_USER.into()),
        secret: mock::QBIT_PASSWORD.into(),
        enabled: false,
        disk_bytes: None,
    };
    let hub = Hub::new(std::time::Duration::from_secs(3600));
    hub.upsert(inst.clone());
    for _ in 0..3 {
        hub.client(&inst).unwrap().status().await.unwrap();
    }
    assert_eq!(signed_in.load(std::sync::atomic::Ordering::SeqCst), 1);
    // Other credentials: another client, not the session of the first ones.
    let wrong = Instance { secret: "other".into(), ..inst };
    assert!(hub.client(&wrong).unwrap().status().await.is_err());
}

#[tokio::test]
async fn fake_qbittorrent_queue_obeys_item_by_item() {
    let _fr = crate::i18n::french();
    let qbit = Arc::new(Mutex::new(mock::Qbit::demo()));
    let url = serve(mock::qbit_app(qbit.clone())).await;
    let c = client(Kind::Qbittorrent, &url, mock::QBIT_USER, mock::QBIT_PASSWORD);
    let queue = c.status().await.unwrap().queue;
    assert!(queue.iter().enumerate().all(|(i, q)| q.priority == Priority::Place(i as u64 + 1)));

    let after = act(&c, &queue[0], "pause").await;
    assert!(after[0].paused && !after[1].paused && !c.status().await.unwrap().paused);
    assert_eq!(after[3].status, "downloading", "the next one takes the free slot");
    assert!(!act(&c, &queue[0], "resume").await[0].paused);

    for (action, want) in [("down", 3), ("up", 2), ("top", 0), ("up", 0), ("bottom", 7), ("down", 7)] {
        assert_eq!(place(&act(&c, &queue[2], action).await, &queue[2]), want, "{action}");
    }

    // Queueing disabled in qBittorrent: no more priority, and a clear refusal.
    let http = reqwest::Client::new();
    let prefs = [("json", r#"{"queueing_enabled":false}"#)];
    http.post(format!("{url}/api/v2/app/setPreferences"))
        .header("cookie", mock::QBIT_SESSION)
        .form(&prefs)
        .send()
        .await
        .unwrap();
    assert!(c.status().await.unwrap().queue.iter().all(|q| q.priority == Priority::Off));
    let refused = c.act_on(&queue[2].id, ItemAction::parse("top").unwrap()).await.unwrap_err();
    assert_eq!(refused.to_string(), "File d'attente désactivée dans qBittorrent");
    assert!(act(&c, &queue[2], "pause").await.iter().any(|q| q.id == queue[2].id && q.paused), "pausing still works");
}

#[tokio::test]
async fn fake_sabnzbd_moves_and_obeys() {
    let sab = Arc::new(Mutex::new(mock::Sab::demo()));
    let advance = |secs: u32| (0..secs).for_each(|_| sab.lock().unwrap().advance(1.0));
    let url = serve(mock::sab_app(sab.clone())).await;
    assert!(
        client(Kind::Sabnzbd, &url, "", "other").status().await.unwrap_err().to_string().contains("API Key Incorrect")
    );
    let c = client(Kind::Sabnzbd, &url, "", mock::SAB_KEY);

    let before = c.status().await.unwrap();
    assert!(before.speed_bps > 20 << 20 && before.eta_secs.is_some() && !before.paused && before.limit == Limit::None);
    let states: Vec<_> = before.queue.iter().map(|q| q.status.as_str()).collect();
    assert_eq!(states, ["Downloading", "Downloading", "Queued", "Paused", "Queued", "Queued", "Queued"]);
    assert!(before.disk_bytes > before.free_bytes);
    advance(5);
    let after = c.status().await.unwrap();
    assert!(
        left(&after) < left(&before) && after.free_bytes < before.free_bytes && after.speed_bps != before.speed_bps
    );

    c.set_limit(Some(5_000_000)).await.unwrap();
    let s = c.status().await.unwrap();
    // SABnzbd gives its speed in KiB/s, to two decimals.
    assert!(s.limit == Limit::Bps(5_000_000) && s.speed_bps.abs_diff(5_000_000) < 11, "{s:?}");
    c.set_limit(None).await.unwrap();
    assert_eq!(c.status().await.unwrap().limit, Limit::None);

    c.pause(None).await.unwrap();
    let s = c.status().await.unwrap();
    assert_eq!((s.paused, s.speed_bps, s.eta_secs, &s.pause_left), (true, 0, None, &None));
    advance(60);
    assert_eq!(left(&c.status().await.unwrap()), left(&s), "while paused, nothing moves");
    c.resume().await.unwrap();
    c.pause(Some(30)).await.unwrap();
    assert_eq!(c.status().await.unwrap().pause_left.as_deref(), Some("30:00"));
    advance(1801);
    assert!(!c.status().await.unwrap().paused, "the timed pause ends by itself");

    let total = c.history(0, 50, None).await.unwrap().total;
    advance(2 * 3600);
    assert_eq!(c.status().await.unwrap().queue_count, 7, "the queue never empties");
    let page = c.history(0, 50, None).await.unwrap();
    assert!(page.total > total && page.items.len() == 50);
    for status in ["Completed", "Failed"] {
        assert!(page.items.iter().any(|i| i.status == status), "{status}");
    }
    let found = c.history(0, 50, Some("phare")).await.unwrap();
    assert!(found.total < page.total && found.items.iter().all(|i| i.name.contains("Phare")));
}

#[tokio::test]
async fn fake_qbittorrent_moves_and_obeys() {
    let qbit = Arc::new(Mutex::new(mock::Qbit::demo()));
    let advance = |secs: u32| (0..secs).for_each(|_| qbit.lock().unwrap().advance(1.0));
    let url = serve(mock::qbit_app(qbit.clone())).await;
    assert!(client(Kind::Qbittorrent, &url, mock::QBIT_USER, "other").status().await.is_err());
    let c = client(Kind::Qbittorrent, &url, mock::QBIT_USER, mock::QBIT_PASSWORD);

    let before = c.status().await.unwrap();
    assert!(before.speed_bps > 0 && before.up_bps > Some(0) && !before.paused && before.disk_bytes.is_none());
    let history = c.history(0, 50, None).await.unwrap();
    for counts in [
        before.queue.iter().map(|q| q.tags.len()).collect::<Vec<_>>(),
        history.items.iter().map(|h| h.tags.len()).collect(),
    ] {
        assert!([0, 1, 3].iter().all(|n| counts.contains(n)), "{counts:?}");
    }
    for state in ["downloading", "stalledDL", "queuedDL", "metaDL", "error", "checkingDL", "stoppedDL"] {
        assert!(before.queue.iter().any(|q| q.status == state), "{state}");
    }
    advance(5);
    let after = c.status().await.unwrap();
    assert!(left(&after) < left(&before));
    assert_eq!(after.failures, Some(after.queue.iter().filter(|q| q.status == "error").count() as u32));

    c.set_limit(Some(2_000_000)).await.unwrap();
    c.set_upload_limit(Some(1_000_000)).await.unwrap();
    let s = c.status().await.unwrap();
    assert_eq!((s.limit, s.up_limit), (Limit::Bps(2_000_000), Some(Limit::Bps(1_000_000))));
    assert_eq!((s.speed_bps, s.up_bps), (2_000_000, Some(1_000_000)));
    c.set_limit(None).await.unwrap();

    c.pause(None).await.unwrap();
    let s = c.status().await.unwrap();
    assert_eq!((s.paused, s.speed_bps, s.up_bps), (true, 0, Some(0)));
    c.resume().await.unwrap();
    assert!(!c.status().await.unwrap().paused);

    let total = c.history(0, 50, None).await.unwrap().total;
    let (mut lowest, mut highest) = (u64::MAX, 0);
    for _ in 0..60 {
        advance(60);
        let s = c.status().await.unwrap();
        assert!(s.queue_count >= 7, "the queue never empties");
        let free = s.free_bytes.unwrap();
        (lowest, highest) = (lowest.min(free), highest.max(free));
    }
    assert!(
        lowest > 10 << 30 && highest < 21 << 30,
        "below the warning threshold of a 140 GB disk, above the critical threshold"
    );
    assert!(c.history(0, 50, None).await.unwrap().total > total);
}

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Demo.Added";

#[tokio::test]
async fn fake_qbittorrent_adds_and_deletes() {
    let _fr = crate::i18n::french();
    let qbit = Arc::new(Mutex::new(mock::Qbit::demo()));
    let c = client(Kind::Qbittorrent, &serve(mock::qbit_app(qbit.clone())).await, mock::QBIT_USER, mock::QBIT_PASSWORD);
    let free = async || c.status().await.unwrap().free_bytes.unwrap();

    // Without the data, the disk does not change; with it, the space is freed.
    let done = c.history(0, 50, None).await.unwrap().items;
    let before = free().await;
    c.delete(&done[0].id, false).await.unwrap();
    assert_eq!(free().await, before);
    c.delete(&done[1].id, true).await.unwrap();
    assert_eq!(free().await, before + done[1].size_bytes);
    let left = c.history(0, 50, None).await.unwrap().items;
    assert!(left.len() == done.len() - 2 && left.iter().all(|h| h.id != done[0].id && h.id != done[1].id));

    // One at a time, and never "all".
    let two = format!("{}|{}", done[2].id, done[3].id);
    for bad in ["", "all", two.as_str(), &done[2].id[1..]] {
        assert!(c.delete(bad, true).await.unwrap_err().to_string().contains("invalide"), "{bad}");
    }
    assert!(c.delete(&done[0].id, true).await.unwrap_err().to_string().contains("n'existe plus"));
    assert_eq!(c.history(0, 50, None).await.unwrap().total, left.len() as u64);

    assert!(c.categories().await.unwrap().contains(&"movies".to_string()));
    for (link, category, name) in [
        (MAGNET, Some("movies"), "Demo.Added"),
        ("https://tracker.example/dl/Demo.Link.torrent?passkey=abc", None, "Demo.Link.torrent"),
    ] {
        c.add(link, category, None).await.unwrap();
        let queue = c.status().await.unwrap().queue;
        let added = queue.iter().find(|q| q.name == name).unwrap();
        assert_eq!(added.category.as_deref(), category);
    }
    for refused in [MAGNET, "https://tracker.example/refused.torrent"] {
        assert!(
            c.add(refused, None, None).await.unwrap_err().to_string().contains("a refusé ce lien"),
            "HTTP 200, but \"Fails.\""
        );
    }
    assert!(c.retry(&done[2].id, None).await.is_err());
}

#[tokio::test]
async fn fake_sabnzbd_adds_and_retries() {
    let _fr = crate::i18n::french();
    let sab = Arc::new(Mutex::new(mock::Sab::demo()));
    let c = client(Kind::Sabnzbd, &serve(mock::sab_app(sab.clone())).await, "", mock::SAB_KEY);
    let categories = c.categories().await.unwrap();
    assert!(categories.contains(&"movies".to_string()) && !categories.contains(&"*".to_string()));
    c.add("https://indexer.example/get/Demo.Link.nzb?apikey=abc", Some("movies"), None).await.unwrap();
    let queue = c.status().await.unwrap().queue;
    assert!(queue.iter().any(|q| q.name == "Demo.Link.nzb" && q.category.as_deref() == Some("movies")));
    assert_eq!(
        c.add("https://indexer.example/refused.nzb", None, None).await.unwrap_err().to_string(),
        "SABnzbd a refusé ce lien"
    );

    let failed: Vec<_> =
        c.history(0, 50, None).await.unwrap().items.into_iter().filter(|h| h.status == "Failed").collect();
    let mut outcomes = vec![];
    for f in &failed {
        let result = c.retry(&f.id, None).await;
        let still = c.history(0, 100, None).await.unwrap().items.iter().any(|h| h.id == f.id);
        assert_eq!(result.is_err(), still, "once retried, it leaves the history; if refused, it stays");
        if let Err(e) = &result {
            assert!(e.to_string().contains("ne peut plus relancer"));
        }
        outcomes.push(result.is_ok());
    }
    assert!(outcomes.contains(&true) && outcomes.contains(&false));
    let queue = c.status().await.unwrap().queue;
    assert!(failed.iter().zip(&outcomes).all(|(f, ok)| !ok || queue.iter().any(|q| q.name == f.name && q.id != f.id)));
    for bad in ["", "a,b", "all files"] {
        assert!(c.retry(bad, None).await.unwrap_err().to_string().contains("invalide"), "{bad}");
    }
    assert!(c.delete(&failed[0].id, true).await.is_err(), "it is in the history, not in the queue");
}

const TORRENT: &[u8] =
    b"d8:announce36:https://t.example/MYSECRET/announce/4:infod4:name10:Demo.Local12:piece lengthi1eee";
const NZB: &[u8] =
    br#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="a"></file></nzb>"#;

/// Sends a file the way the page does, checks included.
async fn add_file(
    c: &Client,
    kind: Kind,
    name: &str,
    data: &'static [u8],
    category: Option<&str>,
) -> Result<(), String> {
    let file = super::files::check_file(kind, name, axum::body::Bytes::from_static(data)).map_err(|e| e.to_string())?;
    c.add_file(&file, category, None).await.map_err(|e| e.to_string())
}

#[tokio::test]
async fn fake_qbittorrent_takes_files() {
    let _fr = crate::i18n::french();
    let qbit = Arc::new(Mutex::new(mock::Qbit::demo()));
    let c = client(Kind::Qbittorrent, &serve(mock::qbit_app(qbit.clone())).await, mock::QBIT_USER, mock::QBIT_PASSWORD);
    let send = async |name, data, category| add_file(&c, Kind::Qbittorrent, name, data, category).await;
    send("Été.torrent", TORRENT, Some("movies")).await.unwrap();
    let added = c.status().await.unwrap().queue.into_iter().find(|q| q.name == "Demo.Local").unwrap();
    assert_eq!(added.category.as_deref(), Some("movies"));
    // A duplicate answers HTTP 200 and "Fails.", an unreadable file HTTP 415: neither is a success.
    for (name, data) in [("other.torrent", TORRENT), ("broken.torrent", b"d3:abc1:de"), ("refused.torrent", TORRENT)] {
        assert_eq!(
            send(name, data, None).await.unwrap_err(),
            "qBittorrent a refusé ce fichier : invalide, ou torrent déjà présent",
            "{name}"
        );
    }
}

#[tokio::test]
async fn fake_sabnzbd_takes_files() {
    let _fr = crate::i18n::french();
    let sab = Arc::new(Mutex::new(mock::Sab::demo()));
    let c = client(Kind::Sabnzbd, &serve(mock::sab_app(sab.clone())).await, "", mock::SAB_KEY);
    let send = async |name, data, category| add_file(&c, Kind::Sabnzbd, name, data, category).await;
    send("Demo.Été.nzb", NZB, Some("tv")).await.unwrap();
    send("Demo.Gz.nzb.gz", b"\x1f\x8b\x08\x00", None).await.unwrap();
    let queue = c.status().await.unwrap().queue;
    assert!(
        queue.iter().any(|q| q.name == "Demo.Été" && q.category.as_deref() == Some("tv"))
            && queue.iter().any(|q| q.name == "Demo.Gz")
    );
    // SABnzbd answers "success" for this duplicate, and files it in the history as failed.
    assert_eq!(send("Demo.Été.nzb", NZB, None).await.unwrap_err(), "SABnzbd a refusé ce fichier : Duplicate NZB");
    for (name, data) in [("empty.nzb", &b"<nzb></nzb>"[..]), ("refused.nzb", NZB)] {
        assert_eq!(
            send(name, data, None).await.unwrap_err(),
            "SABnzbd a refusé ce fichier : illisible, ou déjà présent",
            "{name}"
        );
    }
}

#[tokio::test]
async fn fake_sabnzbd_deletes_one_or_all() {
    let _fr = crate::i18n::french();
    let sab = Arc::new(Mutex::new(mock::Sab::demo()));
    let c = client(Kind::Sabnzbd, &serve(mock::sab_app(sab.clone())).await, "", mock::SAB_KEY);
    let status = async || c.status().await.unwrap();

    let before = status().await;
    for (n, files) in [false, true].into_iter().enumerate() {
        let (item, free) = (&before.queue[n], status().await.free_bytes.unwrap());
        c.delete(&item.id, files).await.unwrap();
        let after = status().await;
        assert!(after.queue_count as usize == 6 - n && after.queue.iter().all(|q| q.id != item.id));
        assert_eq!(after.free_bytes.unwrap() > free, files, "the place comes back only with the files");
        assert!(c.delete(&item.id, files).await.unwrap_err().to_string().contains("plus dans la file"));
    }
    let two = format!("{},{}", before.queue[2].id, before.queue[3].id);
    for bad in ["", "all", "ALL", " ", two.as_str()] {
        assert!(c.delete(bad, true).await.unwrap_err().to_string().contains("invalide"), "{bad}");
        assert!(c.clear(&[before.queue[2].id.clone(), bad.to_string()], true).await.is_err(), "{bad}");
    }
    assert!(c.clear(&[], true).await.is_err());
    assert_eq!(status().await.queue_count, 5);

    // A long queue: more than the page shows.
    for n in 0..60 {
        c.add(&format!("https://i.example/Demo.Long.{n}.nzb"), None, None).await.unwrap();
    }
    let ids = c.queue_ids().await.unwrap();
    assert_eq!((ids.len(), status().await.queue.len()), (65, 50));
    // Added while the dialog was open: it stays.
    c.add("https://i.example/Demo.Sonarr.nzb", None, None).await.unwrap();
    assert_eq!(c.clear(&ids, false).await.unwrap(), (65, 0));
    let left = status().await;
    assert!(left.queue_count == 1 && left.queue[0].name == "Demo.Sonarr.nzb");
    sab.lock().unwrap().advance(1.0);
    assert_eq!(status().await.queue_count, 1, "what was deleted is not replaced");

    // One resists, one finished by itself.
    c.add("https://i.example/Demo.stuck.nzb", None, None).await.unwrap();
    let mut ids = c.queue_ids().await.unwrap();
    ids.push(before.queue[0].id.clone());
    assert_eq!(c.clear(&ids, false).await.unwrap(), (1, 1));
    assert_eq!(c.clear(&[before.queue[0].id.clone()], false).await.unwrap(), (0, 0));
}

#[test]
fn links_are_checked_and_never_repeated() {
    use super::check_link;
    let long = format!("https://a.example/{}", "x".repeat(9000));
    for (kind, link, ok) in [
        (Kind::Qbittorrent, MAGNET, true),
        (Kind::Qbittorrent, " https://a.example/x.torrent?passkey=secret \n", true),
        (Kind::Sabnzbd, "http://a.example/api?t=get&apikey=secret", true),
        (Kind::Sabnzbd, MAGNET, false),
        (Kind::Qbittorrent, "magnet:?dn=secret", false),
        (Kind::Qbittorrent, "https://a.example/secret\nhttps://b.example/", false),
        (Kind::Sabnzbd, "https://a.example/secret\r\nx", false),
        (Kind::Sabnzbd, "ftp://a.example/secret", false),
        (Kind::Sabnzbd, "file:///etc/secret", false),
        (Kind::Qbittorrent, "C:\\secret.torrent", false),
        (Kind::Sabnzbd, "secret", false),
        (Kind::Sabnzbd, "  ", false),
        (Kind::Sabnzbd, long.as_str(), false),
    ] {
        match check_link(kind, link) {
            Ok(clean) => assert!(ok && clean == link.trim(), "{link:?}"),
            Err(e) => assert!(!ok && !e.to_string().contains("secret"), "{link:?}: {e}"),
        }
    }
}

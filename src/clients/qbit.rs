//! Client for the qBittorrent WebUI API v2 (4.x and 5.x), authenticated with its session cookie.
use anyhow::{Result, anyhow, bail};
use reqwest::{StatusCode, header};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use crate::i18n::msg;

use super::files::Upload;
use super::{
    Contacts, HistoryItem, HistoryPage, ItemAction, Limit, Move, Priority, QueueItem, SLOW_TIMEOUT, Status, Tracker,
    TrackerState, host_of, hosts_only,
};

/// qBittorrent's "infinite" ETA (100 days).
const ETA_INFINITE: u64 = 8_640_000;

/// How long the alternative limits are taken as read: they are not in `sync/maindata`, and seldom change.
const ALT_PAIR_FOR: Duration = Duration::from_secs(60);

const DOWNLOADING: &[&str] =
    &["downloading", "forcedDL", "metaDL", "forcedMetaDL", "stalledDL", "queuedDL", "checkingDL"];
const STOPPED: &[&str] = &["pausedDL", "pausedUP", "stoppedDL", "stoppedUP"];

pub struct QbitClient {
    http: reqwest::Client,
    base: String,
    username: String,
    password: String,
    /// Session cookie, as `name=value`.
    session: Mutex<Option<String>>,
    /// Version and its major number, asked once per session.
    version: Mutex<Option<(String, u32)>>,
    /// The alternative limits, and when they were read. `None` inside: they could not be.
    alt_pair: Mutex<Option<(Instant, Option<AltPair>)>>,
    /// qBittorrent refused these credentials: asking again at every reading would get this address banned.
    // ponytail: never retried. The client is rebuilt, hence asked once more, when the instance is saved or tested.
    refused: AtomicBool,
}

/// The alternative limits among the preferences, in bytes per second, 0 for none. The others, which hold passwords, are
/// skipped as they are read.
#[derive(Clone, Copy, Debug, Deserialize)]
struct AltPair {
    alt_dl_limit: u64,
    alt_up_limit: u64,
}

/// qBittorrent keeps whole KiB/s and drops the rest: under one, a limit would become none.
fn whole_kib(bps: Option<u64>) -> u64 {
    bps.map_or(0, |b| ((b + 512) / 1024).max(1) * 1024)
}

fn u(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Tags of a torrent: a single string, "a, b, c".
fn tags(v: &Value) -> Vec<String> {
    v.as_str().unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn limit_of(bps: u64) -> Limit {
    if bps == 0 { Limit::None } else { Limit::Bps(bps) }
}

/// Hash of a torrent. Never "all", which would target them all, nor "|", which would separate several.
pub fn is_hash(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `v5.0.4` → 5.
pub fn parse_major(version: &str) -> Option<u32> {
    version.trim().trim_start_matches('v').split('.').next()?.parse().ok()
}

/// States that need a hand: qBittorrent does nothing more with the torrent.
const FAILED: [&str; 2] = ["error", "missingFiles"];

/// What a reading looks at in `sync/maindata`. A torrent comes with some fifty fields: the others are skipped as they are
/// read, instead of being kept for thousands of torrents at every reading.
#[derive(Deserialize)]
struct Maindata {
    server_state: Option<Value>,
    #[serde(default)]
    torrents: BTreeMap<String, Torrent>,
}

/// Left as sent: a field that is missing or of another type counts as unknown, and never fails the reading.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Torrent {
    name: Value,
    category: Value,
    tags: Value,
    tracker: Value,
    state: Value,
    priority: Value,
    progress: Value,
    ratio: Value,
    uploaded: Value,
    size: Value,
    amount_left: Value,
    eta: Value,
    upspeed: Value,
    completion_on: Value,
}

fn parse_maindata(body: Maindata, version: &str) -> Result<Status> {
    let st = body.server_state.ok_or_else(|| anyhow!(msg!("qBittorrent response without “server_state”")))?;
    let by_hash = body.torrents;
    let torrents: Vec<&Torrent> = by_hash.values().collect();
    let state = |t: &Torrent| t.state.as_str().unwrap_or("").to_string();

    // In queue order; without queueing, the most advanced first.
    let place = |t: &Torrent| if st["queueing"] == true { Some(u(&t.priority)).filter(|p| *p > 0) } else { None };
    // A magnet still without its metadata has nothing left to download either: its state tells it apart.
    // Complete and being checked again, what is not checked yet counts as left: it has nothing to download for all that.
    let done = |t: &Torrent| {
        let state = state(t);
        state == "checkingUP" || (u(&t.amount_left) == 0 && state != "downloading" && !state.ends_with("DL"))
    };
    let (mut complete, mut incomplete): (Vec<_>, Vec<_>) = by_hash.iter().partition(|(_, t)| done(t));
    // As in the history. Same second: any order, as long as it stays the same.
    complete.sort_by_key(|(hash, t)| (std::cmp::Reverse(t.completion_on.as_i64()), *hash));
    incomplete.sort_by(|(_, a), (_, b)| {
        let order = |t: &Torrent| place(t).unwrap_or(u64::MAX);
        order(a)
            .cmp(&order(b))
            .then(b.progress.as_f64().partial_cmp(&a.progress.as_f64()).unwrap_or(std::cmp::Ordering::Equal))
    });
    let eta = torrents
        .iter()
        .filter(|t| DOWNLOADING.contains(&state(t).as_str()))
        .map(|t| u(&t.eta))
        .filter(|e| *e > 0 && *e < ETA_INFINITE)
        .max();
    let paused = !torrents.is_empty() && torrents.iter().all(|t| STOPPED.contains(&state(t).as_str()));

    let item = |(hash, t): (&String, &Torrent)| {
        let done = done(t);
        QueueItem {
            id: if is_hash(hash) { hash.to_string() } else { String::new() },
            paused: STOPPED.contains(&state(t).as_str()),
            priority: if done { Priority::Done } else { place(t).map_or(Priority::Off, Priority::Place) },
            name: t.name.as_str().unwrap_or("?").to_string(),
            category: text(&t.category),
            tags: tags(&t.tags),
            percent: (t.progress.as_f64().unwrap_or(0.0) * 100.0).floor() as u8,
            size_bytes: u(&t.size),
            left_bytes: if done { 0 } else { u(&t.amount_left) },
            // Of a complete torrent, it is the time until its share limit.
            eta_secs: Some(u(&t.eta)).filter(|e| !done && *e > 0 && *e < ETA_INFINITE),
            status: state(t),
            source: t.tracker.as_str().and_then(host_of),
            ratio: t.ratio.as_f64(),
            sent_bytes: t.uploaded.as_f64().map(|v| v as u64),
            up_bps: if done { u(&t.upspeed) } else { 0 },
        }
    };

    Ok(Status {
        speed_bps: u(&st["dl_info_speed"]),
        up_bps: Some(u(&st["up_info_speed"])),
        free_bytes: st.get("free_space_on_disk").map(u),
        disk_bytes: None,
        eta_secs: if paused { None } else { eta },
        paused,
        pause_left: None,
        limit: limit_of(u(&st["dl_rate_limit"])),
        up_limit: Some(limit_of(u(&st["up_rate_limit"]))),
        alt_limits: st["use_alt_speed_limits"].as_bool(),
        alt_pair: None,
        queue_count: incomplete.len() as u32,
        left_bytes: None,
        failures: Some(torrents.iter().filter(|t| FAILED.contains(&state(t).as_str())).count() as u32),
        warnings: None,
        queue: incomplete.into_iter().map(item).collect(),
        complete: complete.into_iter().map(item).collect(),
        version: version.trim_start_matches('v').to_string(),
    })
}

/// Finished torrents, newest to oldest; search and pagination done here.
pub fn parse_completed(list: &Value, start: u64, limit: u64, search: Option<&str>) -> HistoryPage {
    let needle = search.map(str::to_lowercase).filter(|s| !s.is_empty());
    let mut items: Vec<HistoryItem> = list
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|t| needle.as_ref().is_none_or(|n| t["name"].as_str().unwrap_or("").to_lowercase().contains(n)))
        .map(|t| HistoryItem {
            id: t["hash"].as_str().filter(|h| is_hash(h)).unwrap_or_default().to_string(),
            name: t["name"].as_str().unwrap_or("?").to_string(),
            category: text(&t["category"]),
            tags: tags(&t["tags"]),
            size_bytes: u(&t["size"]),
            completed_at: t["completion_on"].as_i64().unwrap_or(0),
            status: HistoryItem::COMPLETED.into(),
            duration_secs: None,
            postproc_secs: None,
            fail_message: None,
            source: t["tracker"].as_str().and_then(host_of),
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.completed_at));
    let total = items.len() as u64;
    let items = items.into_iter().skip(start as usize).take(limit as usize).collect();
    HistoryPage { total, items }
}

/// Response to an add: "Ok." or "Fails.", both with HTTP 200; a JSON count in upcoming versions.
fn accepted(answer: &str) -> bool {
    let counts: Value = serde_json::from_str(answer).unwrap_or_default();
    answer.trim() == "Ok." || u(&counts["success_count"]) + u(&counts["pending_count"]) > 0
}

/// `name=value` of the session cookie: `SID`, or `QBT_SID_<port>` since 5.2.
fn session_cookie(set_cookie: &str) -> Option<String> {
    let pair = set_cookie.split(';').next()?.trim();
    let (name, value) = pair.split_once('=')?;
    let known = name == "SID" || name.starts_with("QBT_SID");
    (known && !value.is_empty()).then(|| pair.to_string())
}

/// One of the trackers of a torrent; `None` for DHT, PeX and LSD, which are in the same list.
fn tracker(v: &Value) -> Option<Tracker> {
    let address = v["url"].as_str()?;
    let known = |v: &Value| v.as_i64().and_then(|n| u64::try_from(n).ok());
    let state = match v["status"].as_u64()? {
        0 => TrackerState::Off,
        1 => TrackerState::Waiting,
        2 => TrackerState::Working,
        3 => TrackerState::Updating,
        5 => TrackerState::Refused,
        6 => TrackerState::Unreachable,
        _ => TrackerState::Failing,
    };
    // Before the first answer, qBittorrent gives zeros.
    let counted = |v| known(v).filter(|_| state == TrackerState::Working);
    Some(Tracker {
        host: host_of(address)?,
        state,
        message: without_key(v["msg"].as_str().unwrap_or_default(), address),
        seeds: counted(&v["num_seeds"]),
        peers: counted(&v["num_leeches"]),
    })
}

/// A tracker that refuses a key may repeat it. What its address holds besides the host leaves the message too.
fn without_key(message: &str, address: &str) -> String {
    let mut text = hosts_only(message);
    if let Ok(url) = reqwest::Url::parse(address) {
        let mut parts: Vec<String> = url.path().split(['/', '.']).map(str::to_string).collect();
        parts.extend(url.query_pairs().flat_map(|(name, value)| [name.into_owned(), value.into_owned()]));
        parts.extend([url.username(), url.password().unwrap_or_default()].map(str::to_string));
        // Short ones and "announce" are words, not keys. The longest first: one may hold another.
        parts.retain(|p| p.len() >= 6 && !["announce", "passkey", "authkey", "torrent_pass"].contains(&p.as_str()));
        parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
        for part in parts {
            text = text.replace(&part, "…");
        }
    }
    text.chars().take(300).collect()
}

impl QbitClient {
    pub fn new(http: reqwest::Client, base: &str, username: &str, password: &str) -> Self {
        QbitClient {
            http,
            base: base.trim_end_matches('/').to_string(),
            username: username.to_string(),
            password: password.to_string(),
            session: Mutex::new(None),
            version: Mutex::new(None),
            alt_pair: Mutex::new(None),
            refused: AtomicBool::new(false),
        }
    }

    /// Returns the session cookie. 5.2 changed the answers: 204 instead of "Ok.", 401 instead of "Fails.".
    async fn login(&self) -> Result<String> {
        let refused = || {
            self.refused.store(true, Ordering::Relaxed);
            anyhow!(msg!("qBittorrent: wrong username or password"))
        };
        if self.refused.load(Ordering::Relaxed) {
            return Err(refused());
        }
        let resp = self
            .http
            .post(format!("{}/api/v2/auth/login", self.base))
            .header(header::REFERER, &self.base)
            .form(&[("username", self.username.as_str()), ("password", self.password.as_str())])
            .send()
            .await
            .map_err(|e| anyhow!(msg!("qBittorrent can't be reached: {0}", crate::clients::why(e))))?;
        match resp.status() {
            StatusCode::UNAUTHORIZED => return Err(refused()),
            StatusCode::FORBIDDEN => bail!(msg!("qBittorrent has blocked this address after too many failed sign-ins")),
            s if !s.is_success() => bail!(msg!("qBittorrent answered HTTP {0} at sign-in", s)),
            _ => {}
        }
        let session =
            resp.headers().get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(session_cookie);
        let body = resp.text().await.unwrap_or_default();
        match session {
            Some(session) => Ok(session),
            None if body.trim() == "Fails." => Err(refused()),
            None => bail!(msg!("qBittorrent did not return a session cookie")),
        }
    }

    /// Authenticated request; reconnects once if the session has expired (403).
    async fn request(&self, post: bool, path: &str, form: &[(&str, &str)]) -> Result<String> {
        self.send(path, |http, url| if post { http.post(url).form(form) } else { http.get(url).query(form) }).await
    }

    async fn send(
        &self,
        path: &str,
        build: impl Fn(&reqwest::Client, String) -> reqwest::RequestBuilder,
    ) -> Result<String> {
        for attempt in 0..2 {
            let session = {
                let mut guard = self.session.lock().await;
                if guard.is_none() {
                    *guard = Some(self.login().await?);
                }
                guard.clone().unwrap()
            };
            let resp = build(&self.http, format!("{}{path}", self.base))
                .header(header::COOKIE, session)
                .header(header::REFERER, &self.base)
                .send()
                .await
                .map_err(|e| anyhow!(msg!("qBittorrent can't be reached: {0}", crate::clients::why(e))))?;
            if matches!(resp.status(), StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED) && attempt == 0 {
                // A lost session is often a restart: maybe of another version.
                *self.session.lock().await = None;
                *self.version.lock().await = None;
                continue;
            }
            // Only the priority actions answer this way, when queueing is disabled.
            if resp.status() == StatusCode::CONFLICT && path.ends_with("Prio") {
                bail!(msg!("Queueing is off in qBittorrent"));
            }
            // Adding: 415 for an unreadable file, and 409 in future versions. An empty answer is not a success.
            if matches!(resp.status(), StatusCode::CONFLICT | StatusCode::UNSUPPORTED_MEDIA_TYPE)
                && path.ends_with("/add")
            {
                return Ok(String::new());
            }
            if !resp.status().is_success() {
                bail!(msg!("qBittorrent answered HTTP {0} on {1}", resp.status(), path));
            }
            return resp
                .text()
                .await
                .map_err(|e| anyhow!(msg!("qBittorrent can't be reached: {0}", crate::clients::why(e))));
        }
        bail!(msg!("qBittorrent refuses the session"))
    }

    async fn json<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let body = self.request(false, path, query).await?;
        serde_json::from_str(&body)
            .map_err(|e| anyhow!(msg!("qBittorrent response can't be read on {0}: {1}", path, e)))
    }

    async fn version(&self) -> Result<(String, u32)> {
        if let Some(known) = self.version.lock().await.clone() {
            return Ok(known);
        }
        let v = self.request(false, "/api/v2/app/version", &[]).await?;
        let known = (v.trim().to_string(), parse_major(&v).unwrap_or(4));
        *self.version.lock().await = Some(known.clone());
        Ok(known)
    }

    async fn major(&self) -> Result<u32> {
        Ok(self.version().await?.1)
    }

    pub async fn status(&self) -> Result<Status> {
        let (version, _) = self.version().await?;
        let mut status = parse_maindata(self.json("/api/v2/sync/maindata", &[("rid", "0")]).await?, &version)?;
        // In force, they are the limits of the reading itself, and may be changed there.
        if status.alt_limits == Some(false) {
            let mut known = self.alt_pair.lock().await;
            if known.is_none_or(|(at, _)| at.elapsed() > ALT_PAIR_FOR) {
                // Nothing worth losing the reading for.
                *known = Some((Instant::now(), self.read_alt_pair().await.ok()));
            }
            let pair = known.and_then(|(_, pair)| pair);
            status.alt_pair = pair.map(|p| (limit_of(p.alt_dl_limit), limit_of(p.alt_up_limit)));
        } else {
            *self.alt_pair.lock().await = None;
        }
        Ok(status)
    }

    async fn read_alt_pair(&self) -> Result<AltPair> {
        self.json("/api/v2/app/preferences", &[]).await
    }

    /// The alternative limits, in force or not: download, then upload.
    pub async fn alt_pair(&self) -> Result<(Limit, Limit)> {
        let p = self.read_alt_pair().await?;
        Ok((limit_of(p.alt_dl_limit), limit_of(p.alt_up_limit)))
    }

    /// Sets the alternative limits without putting them in force. qBittorrent answers "success" whatever it does of them:
    /// they are read again.
    pub async fn set_alt_pair(&self, down: Option<u64>, up: Option<u64>) -> Result<()> {
        let (down, up) = (whole_kib(down), whole_kib(up));
        let wanted = serde_json::json!({"alt_dl_limit": down, "alt_up_limit": up}).to_string();
        self.request(true, "/api/v2/app/setPreferences", &[("json", &wanted)]).await?;
        *self.alt_pair.lock().await = None;
        let kept = self.read_alt_pair().await?;
        if (kept.alt_dl_limit, kept.alt_up_limit) != (down, up) {
            bail!(msg!("qBittorrent did not keep these limits"));
        }
        Ok(())
    }

    pub async fn history(&self, start: u64, limit: u64, search: Option<&str>) -> Result<HistoryPage> {
        let list = self.json("/api/v2/torrents/info", &[("filter", "completed")]).await?;
        Ok(parse_completed(&list, start, limit, search))
    }

    /// Last completed torrents, sorted by qBittorrent itself: the list stays short however many there are.
    pub async fn recent(&self, limit: u64) -> Result<Vec<HistoryItem>> {
        let n = limit.to_string();
        let list = self
            .json(
                "/api/v2/torrents/info",
                &[("filter", "completed"), ("sort", "completion_on"), ("reverse", "true"), ("limit", &n)],
            )
            .await?;
        Ok(parse_completed(&list, 0, limit, None).items)
    }

    pub async fn set_limit(&self, bps: Option<u64>) -> Result<()> {
        self.request(true, "/api/v2/transfer/setDownloadLimit", &[("limit", &bps.unwrap_or(0).to_string())]).await?;
        Ok(())
    }

    pub async fn set_upload_limit(&self, bps: Option<u64>) -> Result<()> {
        self.request(true, "/api/v2/transfer/setUploadLimit", &[("limit", &bps.unwrap_or(0).to_string())]).await?;
        Ok(())
    }

    /// qBittorrent only knows how to switch, in the versions supported here: read first, so that asking for what is
    /// already there changes nothing.
    pub async fn set_alt_limits(&self, on: bool) -> Result<()> {
        let now = self.request(false, "/api/v2/transfer/speedLimitsMode", &[]).await?;
        if (now.trim() == "1") != on {
            self.request(true, "/api/v2/transfer/toggleSpeedLimitsMode", &[]).await?;
        }
        Ok(())
    }

    pub async fn pause(&self, minutes: Option<u32>) -> Result<()> {
        if minutes.is_some() {
            bail!(msg!("qBittorrent has no timed pause"));
        }
        self.set_stopped("all", true).await
    }

    pub async fn resume(&self) -> Result<()> {
        self.set_stopped("all", false).await
    }

    async fn set_stopped(&self, hashes: &str, stopped: bool) -> Result<()> {
        let path = match (self.major().await? >= 5, stopped) {
            (true, true) => "/api/v2/torrents/stop",
            (true, false) => "/api/v2/torrents/start",
            (false, true) => "/api/v2/torrents/pause",
            (false, false) => "/api/v2/torrents/resume",
        };
        self.request(true, path, &[("hashes", hashes)]).await?;
        Ok(())
    }

    pub async fn act_on(&self, id: &str, action: ItemAction) -> Result<()> {
        if !is_hash(id) {
            bail!(msg!("Invalid download identifier"));
        }
        let path = match action {
            ItemAction::Pause => return self.set_stopped(id, true).await,
            ItemAction::Resume => return self.set_stopped(id, false).await,
            ItemAction::Move(Move::Top) => "/api/v2/torrents/topPrio",
            ItemAction::Move(Move::Up) => "/api/v2/torrents/increasePrio",
            ItemAction::Move(Move::Down) => "/api/v2/torrents/decreasePrio",
            ItemAction::Move(Move::Bottom) => "/api/v2/torrents/bottomPrio",
            ItemAction::Level(_) => bail!(msg!("Unknown action")),
        };
        self.request(true, path, &[("hashes", id)]).await?;
        Ok(())
    }

    /// qBittorrent answers "success" even if it does not know the torrent: check first.
    pub async fn delete(&self, id: &str, with_data: bool) -> Result<()> {
        if self.clear(&[id.to_string()], with_data).await? == (0, 0) {
            bail!(msg!("This torrent no longer exists in qBittorrent"));
        }
        Ok(())
    }

    /// Reads the data of a torrent again from the disk, paused or not.
    pub async fn recheck(&self, id: &str) -> Result<()> {
        self.state(id).await?;
        self.request(true, "/api/v2/torrents/recheck", &[("hashes", id)]).await?;
        Ok(())
    }

    /// Files a torrent in this category, which has to exist, or in none.
    pub async fn set_category(&self, id: &str, category: Option<&str>) -> Result<()> {
        self.state(id).await?;
        let wanted = [("hashes", id), ("category", category.unwrap_or_default())];
        self.request(true, "/api/v2/torrents/setCategory", &wanted).await?;
        Ok(())
    }

    /// Contacts the trackers of a torrent without waiting for their next turn. Paused, qBittorrent would answer
    /// "success" and contact nobody.
    pub async fn reannounce(&self, id: &str) -> Result<()> {
        if STOPPED.contains(&self.state(id).await?.as_str()) {
            bail!(msg!("A paused torrent does not contact its trackers"));
        }
        self.request(true, "/api/v2/torrents/reannounce", &[("hashes", id)]).await?;
        Ok(())
    }

    pub async fn reannounce_stuck(&self, ids: &[String]) -> Result<()> {
        // "all" would be every torrent.
        if ids.is_empty() || !ids.iter().all(|id| is_hash(id)) {
            bail!(msg!("Invalid download identifier"));
        }
        self.request(true, "/api/v2/torrents/reannounce", &[("hashes", &ids.join("|"))]).await?;
        Ok(())
    }

    /// The trackers of a torrent, in the order it tries them, and how many it is connected to.
    pub async fn contacts(&self, id: &str) -> Result<Contacts> {
        let t = self.torrent(id).await?;
        let list: Vec<Value> = self.json("/api/v2/torrents/trackers", &[("hash", id)]).await?;
        Ok(Contacts {
            name: t["name"].as_str().unwrap_or("?").to_string(),
            paused: t["state"].as_str().is_some_and(|s| STOPPED.contains(&s)),
            seeds: u(&t["num_seeds"]),
            peers: u(&t["num_leechs"]),
            trackers: list.iter().filter_map(tracker).collect(),
        })
    }

    /// Current state of a torrent, which must be there: an action on an unknown one is a "success" to qBittorrent.
    async fn state(&self, id: &str) -> Result<String> {
        Ok(self.torrent(id).await?["state"].as_str().unwrap_or_default().to_string())
    }

    async fn torrent(&self, id: &str) -> Result<Value> {
        if !is_hash(id) {
            bail!(msg!("Invalid download identifier"));
        }
        let list: Value = self.json("/api/v2/torrents/info", &[("hashes", id)]).await?;
        let found = list
            .as_array()
            .and_then(|l| l.iter().find(|t| t["hash"].as_str().is_some_and(|hash| hash.eq_ignore_ascii_case(id))));
        match found {
            Some(t) => Ok(t.clone()),
            None => bail!(msg!("This torrent no longer exists in qBittorrent")),
        }
    }

    /// Deletes these torrents and no others: how many are gone, and how many are still there.
    pub async fn clear(&self, ids: &[String], with_data: bool) -> Result<(usize, usize)> {
        if ids.is_empty() || !ids.iter().all(|id| is_hash(id)) {
            bail!(msg!("Invalid download identifier"));
        }
        let hashes = ids.join("|");
        let there = self.count(&hashes).await?;
        if there == 0 {
            return Ok((0, 0));
        }
        let files = if with_data { "true" } else { "false" };
        self.request(true, "/api/v2/torrents/delete", &[("hashes", &hashes), ("deleteFiles", files)]).await?;
        // It also answers before it has acted.
        let mut left = self.count(&hashes).await?;
        for _ in 0..5 {
            if left == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            left = self.count(&hashes).await?;
        }
        Ok((there.saturating_sub(left), left))
    }

    /// How many of these torrents, separated by "|", are in qBittorrent.
    async fn count(&self, hashes: &str) -> Result<usize> {
        let list: Value = self.json("/api/v2/torrents/info", &[("hashes", hashes)]).await?;
        let wanted = |t: &Value| {
            t["hash"].as_str().is_some_and(|hash| hashes.split('|').any(|id| id.eq_ignore_ascii_case(hash)))
        };
        Ok(list.as_array().map_or(0, |l| l.iter().filter(|t| wanted(t)).count()))
    }

    pub async fn categories(&self) -> Result<Vec<String>> {
        let body: Value = self.json("/api/v2/torrents/categories", &[]).await?;
        Ok(body.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default())
    }

    pub async fn add(&self, link: &str, category: Option<&str>) -> Result<()> {
        let mut form = vec![("urls", link)];
        form.extend(category.map(|c| ("category", c)));
        if !accepted(&self.request(true, "/api/v2/torrents/add", &form).await?) {
            bail!(msg!("qBittorrent refused this link: invalid, or torrent already there"));
        }
        Ok(())
    }

    pub async fn add_file(&self, file: &Upload, category: Option<&str>) -> Result<()> {
        let build = |http: &reqwest::Client, url: String| {
            let mut form = reqwest::multipart::Form::new().part("torrents", file.part());
            if let Some(c) = category {
                form = form.text("category", c.to_string());
            }
            http.post(url).timeout(SLOW_TIMEOUT).multipart(form)
        };
        if !accepted(&self.send("/api/v2/torrents/add", build).await?) {
            bail!(msg!("qBittorrent refused this file: invalid, or torrent already there"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::http;
    use super::*;

    #[test]
    fn only_a_success_counts_as_added() {
        for yes in [
            "Ok.",
            "Ok.\n",
            r#"{"success_count":1,"failure_count":0,"pending_count":0}"#,
            r#"{"success_count":0,"failure_count":0,"pending_count":1}"#,
        ] {
            assert!(accepted(yes), "{yes}");
        }
        for no in ["Fails.", "", "<html>", r#"{"success_count":0,"failure_count":1,"pending_count":0}"#, "[]"] {
            assert!(!accepted(no), "{no}");
        }
    }

    #[test]
    fn tags_are_split_and_optional() {
        for (value, want) in [
            (serde_json::json!("sonarr, vf,4k , "), vec!["sonarr", "vf", "4k"]),
            (serde_json::json!(""), vec![]),
            (Value::Null, vec![]),
            (serde_json::json!(3), vec![]),
        ] {
            let page = parse_completed(&serde_json::json!([{"name": "a", "tags": value}]), 0, 10, None);
            assert_eq!(page.items[0].tags, want);
        }
    }
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::matchers::{body_string_contains, header as h, method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    fn maindata() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/qbit_maindata.json")).unwrap()
    }

    fn read(body: &Value, version: &str) -> Result<Status> {
        parse_maindata(serde_json::from_value(body.clone()).unwrap(), version)
    }

    #[test]
    fn a_field_of_another_type_does_not_fail_the_reading() {
        let a = "a".repeat(40);
        let mut v = maindata();
        for (key, odd) in [("ratio", "1.5".into()), ("eta", Value::Null), ("tags", 3.into()), ("size", 12.9.into())] {
            v["torrents"][&a][key] = odd;
        }
        let s = read(&v, "v5").unwrap();
        let t = s.item(&a).unwrap();
        assert_eq!((t.ratio, t.eta_secs, t.tags.len(), t.size_bytes), (None, None, 0, 12));
        v.as_object_mut().unwrap().remove("torrents");
        assert!(read(&v, "v5").unwrap().queue.is_empty(), "no torrent yet");
        v.as_object_mut().unwrap().remove("server_state");
        assert!(read(&v, "v5").is_err());
    }

    fn ok() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_string("")
    }

    async fn server(version: &str) -> MockServer {
        let srv = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .and(body_string_contains("password=pw"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("set-cookie", "SID=abc; HttpOnly; path=/")
                    .set_body_string("Ok."),
            )
            .mount(&srv)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Fails."))
            .mount(&srv)
            .await;
        Mock::given(path("/api/v2/app/version"))
            .and(h("cookie", "SID=abc"))
            .respond_with(ResponseTemplate::new(200).set_body_string(version))
            .mount(&srv)
            .await;
        srv
    }

    #[test]
    fn parse_maindata_fixture() {
        let s = read(&maindata(), "v5.0.4").unwrap();
        assert_eq!((s.speed_bps, s.up_bps), (5_242_880, Some(1_048_576)));
        assert_eq!(s.free_bytes, Some(2_000_000_000_000));
        assert_eq!(s.limit, Limit::Bps(10_485_760));
        assert_eq!(s.up_limit, Some(Limit::None));
        assert_eq!(s.eta_secs, Some(1200), "max of the finite ETAs of downloading torrents");
        assert_eq!((s.queue_count, s.queue.iter().map(|q| q.left_bytes).sum::<u64>()), (2, 1_876_000_000));
        let sources: Vec<_> = s.queue.iter().map(|q| q.source.as_deref()).collect();
        assert_eq!(sources, [Some("tracker.example"), None], "the host of the tracker, never its key");
        assert_eq!(s.queue[0].percent, 75);
        assert!(!s.paused);
        assert_eq!(s.version, "5.0.4");
    }

    #[test]
    fn the_queue_follows_the_order_of_qbittorrent() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let order =
            |v: &Value| -> Vec<_> { read(v, "v5").unwrap().queue.into_iter().map(|q| (q.id, q.priority)).collect() };
        let mut v = maindata();
        assert_eq!(order(&v), [(a.clone(), Priority::Place(1)), (b.clone(), Priority::Place(2))]);
        (v["torrents"][&a]["priority"], v["torrents"][&b]["priority"]) = (2.into(), 1.into());
        assert_eq!(order(&v), [(b.clone(), Priority::Place(1)), (a.clone(), Priority::Place(2))]);
        v["server_state"]["queueing"] = false.into();
        assert_eq!(order(&v), [(a, Priority::Off), (b, Priority::Off)], "without queueing: the most advanced first");
    }

    #[test]
    fn complete_torrents_stay_apart_from_the_queue() {
        let (a, c, d) = ("a".repeat(40), "c".repeat(40), "d".repeat(40));
        let mut v = maindata();
        v["torrents"][&a]["ratio"] = 0.25.into();
        v["torrents"][&a]["upspeed"] = 10.into();
        for (key, value) in [("ratio", 1.5.into()), ("upspeed", 2048.into()), ("eta", 60.into())] {
            v["torrents"][&c][key] = value;
        }
        // Stopped, complete, and more recent.
        v["torrents"][&d] = v["torrents"][&c].clone();
        v["torrents"][&d]["state"] = "stoppedUP".into();
        v["torrents"][&d]["completion_on"] = 1_766_180_000.into();
        // A magnet without its metadata: nothing left, as far as qBittorrent knows, but not complete.
        for (hash, state) in [("e", "metaDL"), ("f", "stoppedDL")] {
            v["torrents"][hash.repeat(40)] =
                serde_json::json!({"state": state, "amount_left": 0, "size": -1, "progress": 0, "completion_on": -1});
        }
        let s = read(&v, "v5").unwrap();
        assert_eq!((s.queue_count, s.queue.len()), (4, 4));
        assert_eq!((s.queue[0].ratio, s.queue[0].up_bps), (Some(0.25), 0));
        let complete: Vec<_> = s.complete.iter().map(|q| (q.id.clone(), q.paused, q.priority)).collect();
        assert_eq!(complete, [(d, true, Priority::Done), (c.clone(), false, Priority::Done)]);
        let seeding = s.item(&c).unwrap();
        assert_eq!((seeding.ratio, seeding.up_bps, seeding.eta_secs), (Some(1.5), 2048, None));
    }

    #[test]
    fn a_complete_torrent_being_checked_is_not_a_download() {
        let c = "c".repeat(40);
        let mut v = maindata();
        let before = read(&v, "v5").unwrap();
        for (key, value) in
            [("state", Value::from("checkingUP")), ("amount_left", 900.into()), ("progress", 0.4.into())]
        {
            v["torrents"][&c][key] = value;
        }
        let s = read(&v, "v5").unwrap();
        assert_eq!((s.queue_count, s.left()), (before.queue_count, before.left()));
        let checked = s.complete.iter().find(|q| q.id == c).unwrap();
        assert_eq!((checked.percent, checked.left_bytes), (40, 0), "what was checked, nothing to receive");
    }

    #[tokio::test]
    async fn items_are_paused_resumed_and_moved_one_by_one() {
        let _fr = crate::i18n::french();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        for (version, stop, start) in [("v5.0.4", "stop", "start"), ("v4.6.7", "pause", "resume")] {
            let srv = server(version).await;
            let expect = async |route: &str, answer: ResponseTemplate| {
                let m = Mock::given(method("POST"))
                    .and(path(format!("/api/v2/torrents/{route}")))
                    .and(body_string_contains(format!("hashes={hash}")));
                m.respond_with(answer).expect(1).mount(&srv).await;
            };
            for route in [stop, start, "topPrio", "increasePrio", "decreasePrio"] {
                expect(route, ok()).await;
            }
            expect("bottomPrio", ResponseTemplate::new(409).set_body_string("Torrent queueing must be enabled")).await;
            let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
            for name in ["pause", "resume", "top", "up", "down"] {
                c.act_on(hash, ItemAction::parse(name).unwrap()).await.unwrap();
            }
            let off = c.act_on(hash, ItemAction::Move(Move::Bottom)).await.unwrap_err().to_string();
            assert_eq!(off, "File d'attente désactivée dans qBittorrent");
            // Nothing is sent for "all" or several hashes, nor for a SABnzbd priority.
            let before = srv.received_requests().await.unwrap().len();
            for (id, action) in [("all", "pause"), (&format!("{hash}|{hash}"), "pause"), ("", "top"), (hash, "high")] {
                assert!(c.act_on(id, ItemAction::parse(action).unwrap()).await.is_err(), "{id} {action}");
            }
            assert_eq!(srv.received_requests().await.unwrap().len(), before);
        }
    }

    #[test]
    fn all_stopped_is_paused() {
        let mut v = maindata();
        for t in v["torrents"].as_object_mut().unwrap().values_mut() {
            t["state"] = Value::String("stoppedDL".into());
        }
        let s = read(&v, "v5.0.4").unwrap();
        assert!(s.paused);
        assert_eq!(s.eta_secs, None);
    }

    #[test]
    fn completed_history_is_searched_and_paged() {
        let list = serde_json::json!([
            {"name": "Old.Linux.iso", "size": 10, "completion_on": 100, "category": "software"},
            {"name": "New.Linux.iso", "size": 20, "completion_on": 300, "category": ""},
            {"name": "Album", "size": 30, "completion_on": 200}
        ]);
        let p = parse_completed(&list, 0, 50, Some("linux"));
        assert_eq!(p.total, 2);
        assert_eq!(p.items[0].name, "New.Linux.iso");
        assert_eq!(p.items[0].category, None);
        assert_eq!(parse_completed(&list, 1, 1, None).items[0].name, "Album");
    }

    #[test]
    fn versions() {
        assert_eq!(parse_major("v5.0.4"), Some(5));
        assert_eq!(parse_major("v4.6.7\n"), Some(4));
    }

    #[tokio::test]
    async fn status_logs_in_with_cookie() {
        let srv = server("v5.0.4").await;
        Mock::given(path("/api/v2/sync/maindata"))
            .and(h("cookie", "SID=abc"))
            .respond_with(ResponseTemplate::new(200).set_body_json(maindata()))
            .mount(&srv)
            .await;
        let s = QbitClient::new(http(), &srv.uri(), "admin", "pw").status().await.unwrap();
        assert_eq!(s.queue_count, 2);
    }

    #[tokio::test]
    async fn the_session_cookie_of_5_2_keeps_its_name() {
        let _fr = crate::i18n::french();
        assert_eq!(session_cookie("SID=abc; HttpOnly; path=/").as_deref(), Some("SID=abc"));
        assert_eq!(session_cookie("QBT_SID_8080=a=b; HttpOnly").as_deref(), Some("QBT_SID_8080=a=b"));
        assert_eq!(session_cookie("SID=; path=/"), None);
        assert_eq!(session_cookie("theme=dark; path=/"), None);

        let srv = MockServer::start().await;
        let login = || Mock::given(method("POST")).and(path("/api/v2/auth/login"));
        login()
            .and(body_string_contains("password=pw"))
            .respond_with(
                ResponseTemplate::new(204)
                    .append_header("set-cookie", "theme=dark; path=/")
                    .append_header("set-cookie", "QBT_SID_8080=abc; HttpOnly; SameSite=Lax; path=/"),
            )
            .expect(1)
            .mount(&srv)
            .await;
        login().respond_with(ResponseTemplate::new(401).set_body_string("Unauthorized")).mount(&srv).await;
        Mock::given(path("/api/v2/app/version"))
            .and(h("cookie", "QBT_SID_8080=abc"))
            .respond_with(ResponseTemplate::new(200).set_body_string("v5.3.1"))
            .mount(&srv)
            .await;
        Mock::given(path("/api/v2/sync/maindata"))
            .and(h("cookie", "QBT_SID_8080=abc"))
            .respond_with(ResponseTemplate::new(200).set_body_json(maindata()))
            .mount(&srv)
            .await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
        assert_eq!(c.status().await.unwrap().queue_count, 2);
        c.status().await.unwrap();
        let err = QbitClient::new(http(), &srv.uri(), "admin", "nope").status().await.unwrap_err().to_string();
        assert!(err.contains("mot de passe incorrect"), "{err}");
    }

    /// Against a real qBittorrent: `QBIT_TRIAL_URL` and `QBIT_TRIAL_PASSWORD`, then `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore = "needs a throwaway qBittorrent"]
    async fn a_real_qbittorrent_signs_in_and_answers() {
        let var = |name| std::env::var(name).expect(name);
        let c = QbitClient::new(http(), &var("QBIT_TRIAL_URL"), "admin", &var("QBIT_TRIAL_PASSWORD"));
        for _ in 0..3 {
            let s = c.status().await.unwrap();
            assert!(!s.version.is_empty());
        }
        let wrong = QbitClient::new(http(), &var("QBIT_TRIAL_URL"), "admin", "nope").status().await.unwrap_err();
        assert!(wrong.to_string().contains("wrong username or password"), "{wrong}");
    }

    #[tokio::test]
    async fn wrong_password_is_clear_error() {
        let _fr = crate::i18n::french();
        let srv = server("v5.0.4").await;
        let err = QbitClient::new(http(), &srv.uri(), "admin", "nope").status().await.unwrap_err().to_string();
        assert!(err.contains("mot de passe incorrect"), "{err}");
    }

    #[tokio::test]
    async fn the_alternative_limits_are_read_now_and_then_and_checked_once_set() {
        let srv = server("v5.0.4").await;
        let mut data = super::tests::maindata();
        data["server_state"]["use_alt_speed_limits"] = false.into();
        let maindata = Mock::given(path("/api/v2/sync/maindata"));
        maindata.respond_with(ResponseTemplate::new(200).set_body_json(data)).mount(&srv).await;
        let kept = serde_json::json!({"alt_dl_limit": 2_097_152, "alt_up_limit": 1024, "proxy_password": "secret"});
        let preferences = Mock::given(path("/api/v2/app/preferences"));
        preferences.respond_with(ResponseTemplate::new(200).set_body_json(kept)).mount(&srv).await;
        Mock::given(path("/api/v2/app/setPreferences")).respond_with(ResponseTemplate::new(200)).mount(&srv).await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
        for _ in 0..3 {
            let pair = c.status().await.unwrap().alt_pair;
            assert_eq!(pair, Some((Limit::Bps(2_097_152), Limit::Bps(1024))));
        }
        let asked = srv.received_requests().await.unwrap();
        assert_eq!(asked.iter().filter(|r| r.url.path() == "/api/v2/app/preferences").count(), 1);

        // Under 1 KiB/s, it would become no limit at all.
        c.set_alt_pair(Some(2_097_000), Some(3)).await.unwrap();
        let err = c.set_alt_pair(None, Some(1024)).await.unwrap_err().to_string();
        assert!(err.contains("did not keep"), "{err}");
    }

    #[test]
    fn a_tracker_shows_neither_its_key_nor_dht() {
        let read = |url: &str, status: u64, msg: &str, seeds: i64| {
            tracker(
                &serde_json::json!({"url": url, "status": status, "msg": msg, "num_seeds": seeds, "num_leeches": 3}),
            )
        };
        assert_eq!(read("** [DHT] **", 2, "", 0), None);
        let good = read("udp://t.example:6969/announce", 2, "", 12).unwrap();
        assert_eq!((good.host.as_str(), good.seeds, good.peers), ("t.example", Some(12), Some(3)));
        assert_eq!(read("http://t.example/announce", 2, "", -1).unwrap().seeds, None);
        assert_eq!(read("http://t.example/announce", 1, "", 0).unwrap().seeds, None, "not contacted yet");
        for url in [
            "https://t.example/MYSECRET1/announce",
            "https://t.example/MYSECRET1.announce",
            "https://t.example/announce.php?passkey=MYSECRET1",
            "https://MYSECRET1:x@t.example/announce",
        ] {
            let said = "invalid passkey MYSECRET1, no announce, see https://t.example/help?k=MYSECRET1";
            let got = read(url, 5, said, -1).unwrap();
            assert_eq!(got.message, "invalid passkey …, no announce, see t.example", "{url}");
            assert_eq!((got.host.as_str(), got.state), ("t.example", TrackerState::Refused));
        }
    }

    /// qBittorrent bans an address after a few refused sign-ins: one refusal must not become one per reading.
    #[tokio::test]
    async fn a_refused_sign_in_is_not_tried_again() {
        let srv = server("v5.0.4").await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "nope");
        for _ in 0..3 {
            assert!(c.status().await.is_err());
        }
        let asked = srv.received_requests().await.unwrap();
        assert_eq!(asked.iter().filter(|r| r.url.path() == "/api/v2/auth/login").count(), 1);
    }

    /// One request per reading, not two: the version is asked once per session. A new session asks it again,
    /// as qBittorrent has restarted, maybe as another version.
    #[tokio::test]
    async fn the_version_is_asked_once_per_session() {
        let srv = server("v5.0.4").await;
        let maindata = || Mock::given(path("/api/v2/sync/maindata"));
        maindata().respond_with(ResponseTemplate::new(200).set_body_json(super::tests::maindata())).mount(&srv).await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
        let asked = async || {
            let all = srv.received_requests().await.unwrap();
            all.iter().filter(|r| r.url.path() == "/api/v2/app/version").count()
        };
        for _ in 0..3 {
            c.status().await.unwrap();
        }
        assert_eq!(asked().await, 1);
        maindata().respond_with(ResponseTemplate::new(403)).up_to_n_times(1).with_priority(1).mount(&srv).await;
        c.status().await.unwrap();
        c.status().await.unwrap();
        assert_eq!(asked().await, 2, "session lost, then found again");
    }

    #[tokio::test]
    async fn pause_uses_stop_on_v5_and_pause_on_v4() {
        for (version, route) in [("v5.0.4", "/api/v2/torrents/stop"), ("v4.6.7", "/api/v2/torrents/pause")] {
            let srv = server(version).await;
            Mock::given(method("POST"))
                .and(path(route))
                .and(body_string_contains("hashes=all"))
                .respond_with(ok())
                .expect(1)
                .mount(&srv)
                .await;
            QbitClient::new(http(), &srv.uri(), "admin", "pw").pause(None).await.unwrap();
        }
    }

    #[tokio::test]
    async fn limits_are_sent_in_bytes() {
        let srv = server("v5.0.4").await;
        Mock::given(path("/api/v2/transfer/setDownloadLimit"))
            .and(body_string_contains("limit=5242880"))
            .respond_with(ok())
            .expect(1)
            .mount(&srv)
            .await;
        Mock::given(path("/api/v2/transfer/setUploadLimit"))
            .and(body_string_contains("limit=0"))
            .respond_with(ok())
            .expect(1)
            .mount(&srv)
            .await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
        c.set_limit(Some(5_242_880)).await.unwrap();
        c.set_upload_limit(None).await.unwrap();
        assert!(c.pause(Some(30)).await.is_err());
    }

    /// Answers 403 on the first call (expired session), then 200.
    struct ExpireOnce(Arc<AtomicUsize>);
    impl Respond for ExpireOnce {
        fn respond(&self, _: &Request) -> ResponseTemplate {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_string("")
            }
        }
    }

    #[tokio::test]
    async fn stuck_torrents_are_contacted_in_one_request_never_all() {
        let srv = server("v5.0.4").await;
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let asked = Mock::given(path("/api/v2/torrents/reannounce")).and(body_string_contains(format!("{a}%7C{b}")));
        asked.respond_with(ResponseTemplate::new(200)).expect(1).mount(&srv).await;
        let c = QbitClient::new(http(), &srv.uri(), "admin", "pw");
        c.reannounce_stuck(&[a.clone(), b]).await.unwrap();
        for ids in [vec![], vec!["all".to_string()], vec![a, "all".to_string()]] {
            assert!(c.reannounce_stuck(&ids).await.is_err());
        }
    }

    #[tokio::test]
    async fn expired_session_logs_in_again() {
        let srv = server("v5.0.4").await;
        let calls = Arc::new(AtomicUsize::new(0));
        Mock::given(path("/api/v2/torrents/start")).respond_with(ExpireOnce(calls.clone())).mount(&srv).await;
        QbitClient::new(http(), &srv.uri(), "admin", "pw").resume().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}

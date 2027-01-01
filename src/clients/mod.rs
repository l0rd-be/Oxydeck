//! Clients for the download software, with normalized types.
pub mod files;
#[cfg(test)]
pub(crate) mod mock_tests;
pub mod qbit;
pub mod sab;

use anyhow::{Result, bail};
use serde::Serialize;
use std::time::Duration;

use crate::i18n::msg;
use crate::store::{Instance, Kind};

pub const HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// Where a download comes from: the host alone. A tracker or indexer address often holds a personal key, which
/// must reach neither the screen nor the logs.
pub fn host_of(address: &str) -> Option<String> {
    reqwest::Url::parse(address.trim()).ok()?.host_str().map(str::to_string)
}

/// The same in a whole text: only the host stays of the addresses it holds.
pub fn hosts_only(text: &str) -> String {
    let mut shown = String::new();
    let mut rest = text;
    while let Some(at) = ["http://", "https://"].iter().filter_map(|scheme| rest.find(scheme)).min() {
        let (before, address) = rest.split_at(at);
        let end = address.find(|c: char| c.is_whitespace() || "\"'<>()[]".contains(c)).unwrap_or(address.len());
        shown += before;
        shown += &host_of(&address[..end]).unwrap_or_else(|| "…".into());
        rest = &address[end..];
    }
    shown + rest
}

/// The causes of a network error, down to "Connection refused" or "certificate is expired": alone, reqwest only says
/// "error sending request". Without the address, which holds the API key of SABnzbd.
pub fn why(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut causes = Vec::new();
    let mut cause = std::error::Error::source(&e);
    while let Some(c) = cause {
        causes.push(c.to_string());
        cause = c.source();
    }
    if causes.is_empty() { e.to_string() } else { causes.join(": ") }
}

/// Built once and handed to everything that calls out: one connection pool, certificates read once.
pub fn http() -> reqwest::Client {
    reqwest::Client::builder().timeout(HTTP_TIMEOUT).build().expect("HTTP client")
}
/// For what is done before the answer comes: a large NZB to parse, or many files to delete.
pub const SLOW_TIMEOUT: Duration = Duration::from_secs(60);
/// Most queued downloads fetched from SABnzbd, and torrents shown on a page: enough to reorder them, without weighing it
/// down.
pub const QUEUE_MAX: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub enum Limit {
    #[default]
    None,
    Bps(u64),
    Percent(u8),
}

/// Priority level, in SABnzbd.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Level {
    Force,
    High,
    Normal,
    Low,
}

/// Move within the queue, in qBittorrent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Move {
    Top,
    Up,
    Down,
    Bottom,
}

/// What decides the order of the queue.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Priority {
    Level(Level),
    /// Position, starting at 1.
    Place(u64),
    /// qBittorrent with queueing disabled: everything downloads at once, there is no order.
    Off,
    /// Complete torrent: nothing left to order.
    Done,
}

/// Action on a single download in the queue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemAction {
    Pause,
    Resume,
    Level(Level),
    Move(Move),
}

impl ItemAction {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "pause" => ItemAction::Pause,
            "resume" => ItemAction::Resume,
            "force" => ItemAction::Level(Level::Force),
            "high" => ItemAction::Level(Level::High),
            "normal" => ItemAction::Level(Level::Normal),
            "low" => ItemAction::Level(Level::Low),
            "top" => ItemAction::Move(Move::Top),
            "up" => ItemAction::Move(Move::Up),
            "down" => ItemAction::Move(Move::Down),
            "bottom" => ItemAction::Move(Move::Bottom),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct QueueItem {
    /// Identifier in the software; empty if it does not have the expected form, in which case no action is offered.
    pub id: String,
    /// Paused on its own.
    pub paused: bool,
    pub priority: Priority,
    pub name: String,
    pub category: Option<String>,
    /// qBittorrent only: SABnzbd has none.
    pub tags: Vec<String>,
    pub percent: u8,
    pub size_bytes: u64,
    pub left_bytes: u64,
    pub eta_secs: Option<u64>,
    pub status: String,
    /// Host of the tracker it comes from (qBittorrent only: the queue of SABnzbd does not say).
    pub source: Option<String>,
    /// Sent over received (qBittorrent only). Negative: too large for qBittorrent to say.
    pub ratio: Option<f64>,
    /// Sent since it was added (qBittorrent only).
    pub sent_bytes: Option<u64>,
    /// Upload speed of a complete torrent, 0 otherwise.
    pub up_bps: u64,
}

impl QueueItem {
    /// Running, but receives nothing: no seed answers, or not even the list of its files came (qBittorrent only).
    pub fn is_stuck(&self) -> bool {
        !self.id.is_empty() && ["stalledDL", "metaDL", "forcedMetaDL"].contains(&self.status.as_str())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub speed_bps: u64,
    /// Upload speed (qBittorrent only).
    pub up_bps: Option<u64>,
    pub free_bytes: Option<u64>,
    /// Size of the disk behind `free_bytes` (SABnzbd only: qBittorrent does not give it).
    pub disk_bytes: Option<u64>,
    pub eta_secs: Option<u64>,
    pub paused: bool,
    /// Minutes left on a timed pause, if SAB gives them.
    pub pause_left: Option<String>,
    pub limit: Limit,
    /// Upload limit (qBittorrent only).
    pub up_limit: Option<Limit>,
    /// The second pair of limits is in force, and it is the one that `limit` and `up_limit` give (qBittorrent only).
    pub alt_limits: Option<bool>,
    /// The second pair of limits while it is not in force, download then upload, if it could be read (qBittorrent only).
    pub alt_pair: Option<(Limit, Limit)>,
    /// What is still to download, even beyond what `queue` holds.
    pub queue_count: u32,
    /// Bytes still to receive for the whole queue, even beyond what `queue` holds, if the software gives them.
    pub left_bytes: Option<u64>,
    /// Downloads that failed in the last day (SABnzbd), or torrents in error now (qBittorrent). `None`: not known.
    pub failures: Option<u32>,
    /// Warnings and errors that the software keeps in a list until it is cleared (SABnzbd only).
    pub warnings: Option<u32>,
    /// What is still to download.
    pub queue: Vec<QueueItem>,
    /// Complete torrents still in qBittorrent, seeding or not, most recent first.
    pub complete: Vec<QueueItem>,
    pub version: String,
}

impl Status {
    /// What is still to receive. `None` for a queue longer than what was read, if the software gives no total.
    pub fn left(&self) -> Option<u64> {
        if self.queue.len() < self.queue_count as usize {
            return self.left_bytes;
        }
        Some(self.queue.iter().map(|q| q.left_bytes).sum())
    }

    /// A download by its identifier, complete or not.
    pub fn item(&self, id: &str) -> Option<&QueueItem> {
        self.queue.iter().chain(&self.complete).find(|q| q.id == id)
    }
}

/// Who a torrent is in touch with, to tell why it does not move. No address of a peer: it is personal data.
#[derive(Clone, Debug, PartialEq)]
pub struct Contacts {
    pub name: String,
    pub paused: bool,
    /// Connected right now.
    pub seeds: u64,
    pub peers: u64,
    pub trackers: Vec<Tracker>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tracker {
    pub host: String,
    pub state: TrackerState,
    /// What it answered, without any address nor key.
    pub message: String,
    /// Those it knows, if it said so.
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackerState {
    Off,
    /// Not contacted yet.
    Waiting,
    Working,
    Updating,
    /// Without a reason: until qBittorrent 5, every failure.
    Failing,
    /// It answered, to refuse.
    Refused,
    Unreachable,
}

/// What SABnzbd reports in its list of warnings.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    /// An error, not only a warning.
    pub error: bool,
    /// Its first line, addresses cut down to their host.
    pub text: String,
    /// In seconds; 0 if unknown.
    pub at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryItem {
    /// Identifier in the software; empty if it does not have the expected form, as in the queue.
    pub id: String,
    pub name: String,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub size_bytes: u64,
    pub completed_at: i64,
    pub status: String,
    pub duration_secs: Option<u64>,
    pub postproc_secs: Option<u64>,
    pub fail_message: Option<String>,
    /// Host of the tracker or indexer it came from, if the software knows.
    pub source: Option<String>,
}

impl HistoryItem {
    /// SABnzbd's word for a download that succeeded: qBittorrent's finished torrents borrow it.
    pub const COMPLETED: &str = "Completed";

    /// How it ended: true if it succeeded, false if it failed, nothing while SABnzbd is still working on it.
    pub fn outcome(&self) -> Option<bool> {
        match self.status.as_str() {
            Self::COMPLETED => Some(true),
            "Failed" => Some(false),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryPage {
    pub total: u64,
    pub items: Vec<HistoryItem>,
}

/// Beyond this it is no longer a link: a magnet with all its trackers rarely takes half of it.
const LINK_MAX: usize = 8192;

/// Link to add, without its surrounding whitespace. It often contains a personal key: no message repeats it.
pub fn check_link(kind: Kind, raw: &str) -> Result<&str> {
    let link = raw.trim();
    if link.is_empty() {
        bail!(msg!("Missing link"));
    }
    // A line break would turn it into several, on the qBittorrent side.
    let plain = link.len() <= LINK_MAX && !link.chars().any(char::is_control);
    let lower = link.to_lowercase();
    if lower.starts_with("magnet:") {
        if kind != Kind::Qbittorrent {
            bail!(msg!("A magnet link goes to qBittorrent, not SABnzbd"));
        }
        if plain
            && lower.starts_with("magnet:?")
            && ["xt=urn:btih:", "xt=urn:btmh:"].iter().any(|xt| lower.contains(xt))
        {
            return Ok(link);
        }
    } else if plain && reqwest::Url::parse(link).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()) {
        return Ok(link);
    }
    match kind {
        Kind::Sabnzbd => bail!(msg!("Invalid link: an http or https address is expected")),
        Kind::Qbittorrent => bail!(msg!("Invalid link: a magnet or an http or https address is expected")),
    }
}

pub enum Client {
    Sab(sab::SabClient),
    Qbit(Box<qbit::QbitClient>),
}

/// Same call on either software.
macro_rules! each {
    ($client:expr, $c:ident => $call:expr) => {
        match $client {
            Client::Sab($c) => $call,
            Client::Qbit($c) => $call,
        }
    };
}

impl Client {
    pub fn new(inst: &Instance, http: reqwest::Client) -> Self {
        match inst.kind {
            Kind::Sabnzbd => Client::Sab(sab::SabClient::new(http, &inst.base_url, &inst.secret)),
            Kind::Qbittorrent => Client::Qbit(Box::new(qbit::QbitClient::new(
                http,
                &inst.base_url,
                inst.username.as_deref().unwrap_or_default(),
                &inst.secret,
            ))),
        }
    }

    pub async fn status(&self) -> Result<Status> {
        each!(self, c => c.status().await)
    }

    pub async fn history(&self, start: u64, limit: u64, search: Option<&str>) -> Result<HistoryPage> {
        each!(self, c => c.history(start, limit, search).await)
    }

    /// The `limit` downloads that ended last, most recent first: what browser notifications watch.
    pub async fn recent(&self, limit: u64) -> Result<Vec<HistoryItem>> {
        Ok(match self {
            Client::Sab(c) => c.history(0, limit, None).await?.items,
            Client::Qbit(c) => c.recent(limit).await?,
        })
    }

    /// Bytes per second; `None` = unlimited.
    pub async fn set_limit(&self, bps: Option<u64>) -> Result<()> {
        each!(self, c => c.set_limit(bps).await)
    }

    pub async fn pause(&self, minutes: Option<u32>) -> Result<()> {
        each!(self, c => c.pause(minutes).await)
    }

    pub async fn resume(&self) -> Result<()> {
        each!(self, c => c.resume().await)
    }

    /// Puts the second pair of limits in force, or the usual one (qBittorrent only).
    pub async fn set_alt_limits(&self, on: bool) -> Result<()> {
        match self {
            Client::Qbit(c) => c.set_alt_limits(on).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// The second pair of limits, in force or not: download, then upload (qBittorrent only).
    pub async fn alt_pair(&self) -> Result<(Limit, Limit)> {
        match self {
            Client::Qbit(c) => c.alt_pair().await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Sets that second pair, in bytes per second; `None` = unlimited (qBittorrent only).
    pub async fn set_alt_pair(&self, down: Option<u64>, up: Option<u64>) -> Result<()> {
        match self {
            Client::Qbit(c) => c.set_alt_pair(down, up).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Acts on a single download. An identifier of unexpected form is refused before anything is sent.
    pub async fn act_on(&self, id: &str, action: ItemAction) -> Result<()> {
        each!(self, c => c.act_on(id, action).await)
    }

    /// Files a torrent, or a download from the queue of SABnzbd, in one of `categories`, or in none.
    pub async fn set_category(&self, id: &str, category: Option<&str>) -> Result<()> {
        each!(self, c => c.set_category(id, category).await)
    }

    /// Deletes a torrent, or a download from the queue of SABnzbd, along with its files if `with_data`.
    pub async fn delete(&self, id: &str, with_data: bool) -> Result<()> {
        each!(self, c => c.delete(id, with_data).await)
    }

    /// Identifiers of the whole queue (SABnzbd only).
    pub async fn queue_ids(&self) -> Result<Vec<String>> {
        match self {
            Client::Sab(c) => c.queue_ids().await,
            Client::Qbit(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Deletes these torrents, or these downloads from the queue of SABnzbd, and no others: how many are gone, and how
    /// many are still there.
    pub async fn clear(&self, ids: &[String], with_data: bool) -> Result<(usize, usize)> {
        each!(self, c => c.clear(ids, with_data).await)
    }

    /// Reads the data of a torrent again from the disk (qBittorrent only).
    pub async fn recheck(&self, id: &str) -> Result<()> {
        match self {
            Client::Qbit(c) => c.recheck(id).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Contacts the trackers of a torrent at once (qBittorrent only).
    pub async fn reannounce(&self, id: &str) -> Result<()> {
        match self {
            Client::Qbit(c) => c.reannounce(id).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// The same for several torrents that the last reading showed running.
    pub async fn reannounce_stuck(&self, ids: &[String]) -> Result<()> {
        match self {
            Client::Qbit(c) => c.reannounce_stuck(ids).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// The trackers of a torrent, and how many it is connected to (qBittorrent only).
    pub async fn contacts(&self, id: &str) -> Result<Contacts> {
        match self {
            Client::Qbit(c) => c.contacts(id).await,
            Client::Sab(_) => bail!(msg!("Unknown action")),
        }
    }

    /// The list of warnings, most recent first (SABnzbd only).
    pub async fn warnings(&self) -> Result<Vec<Warning>> {
        match self {
            Client::Sab(c) => c.warnings().await,
            Client::Qbit(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Empties the list of warnings, in the software too (SABnzbd only).
    pub async fn clear_warnings(&self) -> Result<()> {
        match self {
            Client::Sab(c) => c.clear_warnings().await,
            Client::Qbit(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Empties the history, in the software too; the files stay (SABnzbd only).
    pub async fn clear_history(&self) -> Result<()> {
        match self {
            Client::Sab(c) => c.clear_history().await,
            Client::Qbit(_) => bail!(msg!("Unknown action")),
        }
    }

    /// Retries a failed download from the history, with the password of its archive if one is given (SABnzbd only).
    pub async fn retry(&self, id: &str, password: Option<&str>) -> Result<()> {
        match self {
            Client::Sab(c) => c.retry(id, password).await,
            Client::Qbit(_) => bail!(msg!("Unknown action")),
        }
    }

    pub async fn categories(&self) -> Result<Vec<String>> {
        each!(self, c => c.categories().await)
    }

    /// Hands over a link already checked by `check_link`. Oxydeck never opens it. Only SABnzbd unpacks, and takes the
    /// password of an archive.
    pub async fn add(&self, link: &str, category: Option<&str>, password: Option<&str>) -> Result<()> {
        match self {
            Client::Sab(c) => c.add(link, category, password).await,
            Client::Qbit(_) if password.is_some() => bail!(msg!("Unknown action")),
            Client::Qbit(c) => c.add(link, category).await,
        }
    }

    /// Hands over a file already seen by `check_file`.
    pub async fn add_file(&self, file: &files::Upload, category: Option<&str>, password: Option<&str>) -> Result<()> {
        match self {
            Client::Sab(c) => c.add_file(file, category, password).await,
            Client::Qbit(_) if password.is_some() => bail!(msg!("Unknown action")),
            Client::Qbit(c) => c.add_file(file, category).await,
        }
    }

    /// Upload limit (qBittorrent only).
    pub async fn set_upload_limit(&self, bps: Option<u64>) -> Result<()> {
        match self {
            Client::Sab(_) => bail!(msg!("SABnzbd uploads nothing: no upload limit")),
            Client::Qbit(c) => c.set_upload_limit(bps).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn only_the_host_of_a_source_is_kept() {
        for (address, host) in [
            ("https://tracker.example:8443/announce/PERSONALKEY", Some("tracker.example")),
            ("udp://tracker.example:6969/announce?passkey=KEY", Some("tracker.example")),
            ("https://user:KEY@indexer.example/details/1", Some("indexer.example")),
            // What qBittorrent writes for a torrent without a tracker, and a file sent by Sonarr.
            ("** [DHT] **", None),
            ("Some.Release.nzb", None),
            ("", None),
        ] {
            assert_eq!(host_of(address).as_deref(), host, "{address}");
        }
    }
}

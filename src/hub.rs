//! In-memory state: latest reading and 2 h history of each instance, fed by one task per instance.
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::watch, task::JoinHandle};

use crate::clients::{Client, HistoryItem, QueueItem, Status};
use crate::i18n::msg;
use crate::store::{Instance, Store};

/// Duration kept, that of the longest graph.
const KEEP_MS: i64 = 2 * 3600 * 1000;
/// Safety cap: 2 h at one second, the shortest period, i.e. under 300 KB per instance.
pub const CAPACITY: usize = 7200;
/// Readings go to the database together, this often and at shutdown: one write per reading would wear out an SD card.
const SAVE_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Sample {
    pub ts: i64,
    pub speed_bps: u64,
    pub up_bps: Option<u64>,
    /// Period in force at that moment, in ms: a longer gap is an outage, even if the period has changed since.
    pub every: u32,
}

/// Readings of an instance to write to the database.
pub struct Batch {
    pub instance: i64,
    /// What the database holds of it is worth nothing any more.
    pub afresh: bool,
    pub new: Vec<Sample>,
}

/// How many of the last ended downloads each reading looks at, for notifications.
const RECENT: u64 = 20;
/// Ends kept for pages that come back late: far more than happen between two of their requests.
const ENDS_KEPT: usize = 200;
/// A page that wants notifications asks at least every minute, even in the background:
/// past this delay with no request, nobody is watching and the ends are no longer read.
const WATCHED_MS: i64 = 150_000;

/// A download that just ended, for browser notifications.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct End {
    /// Order of arrival, from 1: a page asks for what came after the last one it saw.
    pub seq: u64,
    pub instance: i64,
    pub name: String,
    pub ok: bool,
}

#[derive(Default)]
struct Ends {
    last: u64,
    list: VecDeque<End>,
}

/// What the previous list of ended downloads said.
struct Seen {
    ids: HashSet<String>,
    /// End of the oldest one, when the list was full: older ones exist, and take the place of those deleted.
    oldest: Option<i64>,
}

/// Downloads that reached their end since the previous list, as (name, succeeded).
/// The first list only sets the starting point: what had already ended is never announced.
fn newly_ended(seen: &mut Option<Seen>, items: &[HistoryItem]) -> Vec<(String, bool)> {
    let ended: Vec<&HistoryItem> = items.iter().filter(|i| !i.id.is_empty() && i.outcome().is_some()).collect();
    let new = match seen {
        Some(seen) => ended
            .iter()
            .filter(|i| !seen.ids.contains(&i.id) && seen.oldest.is_none_or(|t| i.completed_at > t))
            .map(|i| (i.name.clone(), i.outcome() == Some(true)))
            .collect(),
        None => Vec::new(),
    };
    let full = items.len() as u64 >= RECENT;
    *seen = Some(Seen {
        ids: ended.iter().map(|i| i.id.clone()).collect(),
        oldest: ended.iter().map(|i| i.completed_at).min().filter(|_| full),
    });
    new
}

/// How long a torrent stays stuck before its trackers are contacted. qBittorrent then ignores the interval they ask
/// for, and a tracker may ban whoever insists: the next contacts are far apart, whatever the torrent does meanwhile.
const STUCK: Duration = Duration::from_secs(5 * 60);
const SECOND_CONTACT: Duration = Duration::from_secs(30 * 60);
const NEXT_CONTACTS: Duration = Duration::from_secs(60 * 60);
/// At most this many at each reading: after an outage, hundreds of torrents may be stuck together.
const CONTACTS_MAX: usize = 20;

/// A torrent that is stuck, or was contacted not long ago.
#[derive(Default)]
struct Stuck {
    since: Option<Instant>,
    contacted: Option<Instant>,
    times: u32,
}

/// The torrents whose trackers are to be contacted now. They count as contacted, even if it then fails.
fn to_contact(known: &mut HashMap<String, Stuck>, queue: &[QueueItem], now: Instant) -> Vec<String> {
    let stuck: HashSet<&str> = queue.iter().filter(|q| q.is_stuck()).map(|q| q.id.as_str()).collect();
    known.retain(|id, k| {
        if !stuck.contains(id.as_str()) {
            k.since = None;
        }
        k.since.is_some() || k.contacted.is_some_and(|t| now.duration_since(t) < NEXT_CONTACTS)
    });
    let mut due = Vec::new();
    for q in queue.iter().filter(|q| q.is_stuck()) {
        let k = known.entry(q.id.clone()).or_default();
        let since = *k.since.get_or_insert(now);
        let wait = if k.times == 1 { SECOND_CONTACT } else { NEXT_CONTACTS };
        let rested = k.contacted.is_none_or(|t| now.duration_since(t) >= wait);
        if now.duration_since(since) >= STUCK && rested && due.len() < CONTACTS_MAX {
            k.contacted = Some(now);
            k.times += 1;
            due.push(q.id.clone());
        }
    }
    due
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub at: i64,
    pub online: bool,
    /// Kept as is: everyone reads it in their own language.
    pub last_error: Option<Arc<anyhow::Error>>,
    /// Shared: each page reads it several times, and it holds every torrent.
    pub status: Option<Arc<Status>>,
}

struct Entry {
    instance: Instance,
    /// The same for the readings and the actions: qBittorrent keeps its session.
    client: Option<Arc<Client>>,
    snapshot: Snapshot,
    samples: VecDeque<Sample>,
    /// Moment of the last reading written to the database. `None`: what it holds is not from these.
    stored: Option<i64>,
    task: Option<JoinHandle<()>>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

#[derive(Clone)]
pub struct Hub {
    inner: Arc<RwLock<HashMap<i64, Entry>>>,
    poll: Arc<watch::Sender<Duration>>,
    epoch: i64,
    ends: Arc<Mutex<Ends>>,
    /// Last request for notifications, in ms.
    watched: Arc<AtomicI64>,
    /// Contact the trackers of stuck torrents.
    reannounce: Arc<AtomicBool>,
    http: reqwest::Client,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

/// Client of an instance. A secret that can't be decrypted is never sent as an empty one:
/// qBittorrent would count each reading as a failed sign-in.
fn connect(inst: &Instance, http: reqwest::Client) -> anyhow::Result<Arc<Client>> {
    if inst.secret.is_empty() {
        anyhow::bail!(msg!("can't decrypt the secret (did OXYDECK_SECRET_KEY change?)"));
    }
    Ok(Arc::new(Client::new(inst, http)))
}

/// Adds a reading and forgets those no longer used by any graph.
fn push(samples: &mut VecDeque<Sample>, new: Sample) {
    while samples.len() >= CAPACITY || samples.front().is_some_and(|s| s.ts < new.ts - KEEP_MS) {
        samples.pop_front();
    }
    samples.push_back(new);
}

/// An outage goes to the log once, or when its cause changes: at every reading, one instance would fill it.
fn is_news(last: Option<&anyhow::Error>, err: &anyhow::Error) -> bool {
    last.is_none_or(|last| format!("{last:#}") != format!("{err:#}"))
}

impl Hub {
    pub fn new(poll: Duration) -> Self {
        Hub {
            inner: Default::default(),
            poll: Arc::new(watch::Sender::new(poll)),
            epoch: now_ms(),
            ends: Default::default(),
            watched: Default::default(),
            reannounce: Default::default(),
            http: crate::clients::http(),
        }
    }

    /// Changes the period of all instances, without waiting for the current period to end.
    /// The HTTP client of every instance, and of the rest of Oxydeck.
    pub fn http(&self) -> reqwest::Client {
        self.http.clone()
    }

    pub fn set_poll(&self, poll: Duration) {
        self.poll.send_replace(poll);
    }

    pub fn set_reannounce(&self, on: bool) {
        self.reannounce.store(on, Ordering::Relaxed);
    }

    pub fn poll(&self) -> Duration {
        *self.poll.borrow()
    }

    /// Start-up identifier: changes if the process restarts (the client then reloads everything).
    pub fn epoch(&self) -> i64 {
        self.epoch
    }

    /// Adds or replaces an instance. A change of URL or secret clears the history.
    pub fn upsert(&self, instance: Instance) {
        let mut map = self.inner.write().unwrap();
        let (samples, stored) = match map.remove(&instance.id) {
            Some(mut old) if old.instance.base_url == instance.base_url && old.instance.secret == instance.secret => {
                (std::mem::take(&mut old.samples), old.stored)
            }
            _ => (VecDeque::new(), None),
        };
        // Without a client nothing is read: the reason stays on screen, instead of "connecting…" for ever.
        let (client, snapshot) = match connect(&instance, self.http()) {
            Ok(client) => (Some(client), Snapshot::default()),
            Err(e) => {
                tracing::error!(instance = instance.id, "no reading: {e:#}");
                (None, Snapshot { at: now_ms(), last_error: Some(Arc::new(e)), ..Snapshot::default() })
            }
        };
        let task = client.clone().filter(|_| instance.enabled).map(|c| self.spawn(instance.id, c));
        map.insert(instance.id, Entry { instance, client, snapshot, samples, stored, task });
    }

    /// Client of an instance, shared with its readings as long as it says the same thing as `inst`.
    pub fn client(&self, inst: &Instance) -> anyhow::Result<Arc<Client>> {
        let same = |i: &Instance| {
            (i.kind, &i.base_url, &i.username, &i.secret) == (inst.kind, &inst.base_url, &inst.username, &inst.secret)
        };
        let known =
            self.inner.read().unwrap().get(&inst.id).filter(|e| same(&e.instance)).and_then(|e| e.client.clone());
        known.map_or_else(|| connect(inst, self.http()), Ok)
    }

    pub fn remove(&self, id: i64) {
        self.inner.write().unwrap().remove(&id);
        // The next instance may get the same id, and be shown to other accounts.
        self.ends.lock().unwrap().list.retain(|e| e.instance != id);
    }

    /// Puts back the readings of an instance kept in the database, before those made since.
    pub fn restore(&self, id: i64, store: &Store) -> anyhow::Result<()> {
        let now = now_ms();
        let mut kept = VecDeque::from(store.samples(id, now - KEEP_MS, now)?);
        if let Some(e) = self.inner.write().unwrap().get_mut(&id) {
            e.stored = kept.back().map(|s| s.ts);
            for s in std::mem::take(&mut e.samples) {
                push(&mut kept, s);
            }
            e.samples = kept;
        }
        Ok(())
    }

    /// Writes to the database the readings it does not have yet.
    pub fn save(&self, store: &Store) -> anyhow::Result<()> {
        let batch = |(id, e): (&i64, &mut Entry)| {
            let last = e.stored.replace(e.samples.back().map_or(i64::MIN, |s| s.ts));
            let new = e.samples.iter().filter(|s| last.is_none_or(|l| s.ts > l)).copied().collect();
            Batch { instance: *id, afresh: last.is_none(), new }
        };
        let batches: Vec<Batch> = self.inner.write().unwrap().iter_mut().map(batch).collect();
        let saved = store.save_samples(&batches, now_ms() - KEEP_MS);
        if saved.is_err() {
            // Everything goes again next time.
            self.inner.write().unwrap().values_mut().for_each(|e| e.stored = None);
        }
        saved
    }

    /// Saves the readings from time to time, for as long as Oxydeck runs.
    pub async fn keep_saving(self, store: Arc<Store>) {
        loop {
            tokio::time::sleep(SAVE_EVERY).await;
            let (hub, store) = (self.clone(), store.clone());
            // A slow disk must hold up neither the pages nor the readings.
            if let Ok(Err(e)) = tokio::task::spawn_blocking(move || hub.save(&store)).await {
                tracing::warn!("the readings of the charts were not saved: {e:#}");
            }
        }
    }

    fn spawn(&self, id: i64, client: Arc<Client>) -> JoinHandle<()> {
        let hub = self.clone();
        let mut poll = self.poll.subscribe();
        tokio::spawn(async move {
            let every = |poll: Duration| {
                let mut tick = tokio::time::interval(poll);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                tick
            };
            let mut tick = every(*poll.borrow_and_update());
            let mut seen = None;
            let mut stuck = HashMap::new();
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    Ok(()) = poll.changed() => {
                        tick = every(*poll.borrow_and_update());
                        continue;
                    }
                }
                if !hub.record(id, client.status().await) {
                    break;
                }
                let snapshot = hub.snapshot(id).filter(|s| s.online).and_then(|s| s.status);
                if let Some(status) = snapshot {
                    hub.contact_stuck(id, &client, &mut stuck, &status.queue).await;
                }
                // Ends are read only while a page wants them; afterwards, a new starting point.
                if !hub.watched() {
                    seen = None;
                } else if let Ok(items) = client.recent(RECENT).await {
                    let new = newly_ended(&mut seen, &items);
                    hub.announce(id, new);
                }
            }
        })
    }

    async fn contact_stuck(&self, id: i64, client: &Client, known: &mut HashMap<String, Stuck>, queue: &[QueueItem]) {
        if !self.reannounce.load(Ordering::Relaxed) {
            // Turned on again, it waits afresh, and still knows the last contacts.
            known.values_mut().for_each(|k| k.since = None);
            return;
        }
        let due = to_contact(known, queue, Instant::now());
        if due.is_empty() {
            return;
        }
        match client.reannounce_stuck(&due).await {
            Ok(()) => tracing::info!(instance = id, torrents = due.len(), "contacted the trackers of stuck torrents"),
            Err(e) => tracing::warn!(instance = id, "the trackers of stuck torrents were not contacted: {e:#}"),
        }
    }

    /// A page wants notifications: the ends are read for a while.
    pub fn watch_ends(&self) {
        self.watched.store(now_ms(), Ordering::Relaxed);
    }

    fn watched(&self) -> bool {
        now_ms() - self.watched.load(Ordering::Relaxed) < WATCHED_MS
    }

    pub(crate) fn announce(&self, instance: i64, new: Vec<(String, bool)>) {
        let mut ends = self.ends.lock().unwrap();
        for (name, ok) in new {
            ends.last += 1;
            let seq = ends.last;
            if ends.list.len() >= ENDS_KEPT {
                ends.list.pop_front();
            }
            ends.list.push_back(End { seq, instance, name, ok });
        }
    }

    /// Ends after `after`, and the number of the last one: a page that has seen nothing yet starts from there.
    pub fn ends_after(&self, after: Option<u64>) -> (u64, Vec<End>) {
        let ends = self.ends.lock().unwrap();
        let list = after.map(|a| ends.list.iter().filter(|e| e.seq > a).cloned().collect()).unwrap_or_default();
        (ends.last, list)
    }

    /// Records a reading; returns `false` if the instance no longer exists.
    pub fn record(&self, id: i64, result: anyhow::Result<Status>) -> bool {
        let mut map = self.inner.write().unwrap();
        let Some(e) = map.get_mut(&id) else { return false };
        let at = now_ms();
        match result {
            Ok(status) => {
                if e.snapshot.last_error.is_some() {
                    tracing::info!(instance = id, "reading works again");
                }
                let every = u32::try_from(self.poll().as_millis()).unwrap_or(u32::MAX);
                push(&mut e.samples, Sample { ts: at, speed_bps: status.speed_bps, up_bps: status.up_bps, every });
                e.snapshot = Snapshot { at, online: true, last_error: None, status: Some(Arc::new(status)) };
            }
            Err(err) => {
                if is_news(e.snapshot.last_error.as_deref(), &err) {
                    tracing::warn!(instance = id, "reading failed: {err:#}");
                }
                e.snapshot.at = at;
                e.snapshot.online = false;
                e.snapshot.last_error = Some(Arc::new(err));
            }
        }
        true
    }

    pub fn snapshot(&self, id: i64) -> Option<Snapshot> {
        self.inner.read().unwrap().get(&id).map(|e| e.snapshot.clone())
    }

    /// Every instance with its last reading, to watch them all.
    pub fn instances(&self) -> Vec<(Instance, Snapshot)> {
        self.inner.read().unwrap().values().map(|e| (e.instance.clone(), e.snapshot.clone())).collect()
    }

    /// Readings strictly later than `since` (ms).
    pub fn samples_since(&self, id: i64, since: Option<i64>) -> Option<Vec<Sample>> {
        let map = self.inner.read().unwrap();
        let e = map.get(&id)?;
        let since = since.unwrap_or(i64::MIN);
        Some(e.samples.iter().filter(|s| s.ts > since).copied().collect())
    }

    #[cfg(test)]
    fn is_running(&self, id: i64) -> bool {
        self.inner.read().unwrap().get(&id).and_then(|e| e.task.as_ref()).is_some_and(|t| !t.is_finished())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Kind;

    fn inst(id: i64, enabled: bool) -> Instance {
        Instance {
            id,
            kind: Kind::Sabnzbd,
            name: "t".into(),
            base_url: "http://127.0.0.1:1".into(),
            username: None,
            secret: "k".into(),
            enabled,
            disk_bytes: None,
        }
    }

    fn status(speed: u64) -> Status {
        Status { speed_bps: speed, free_bytes: Some(1), ..Default::default() }
    }

    #[tokio::test]
    async fn buffer_is_capped() {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(inst(1, false));
        for i in 0..(CAPACITY as u64 + 10) {
            hub.record(1, Ok(status(i)));
        }
        let all = hub.samples_since(1, None).unwrap();
        assert_eq!(all.len(), CAPACITY);
        assert_eq!(all[0].speed_bps, 10);
    }

    #[test]
    fn a_stuck_torrent_is_contacted_now_and_then() {
        let torrent = |id: &str, status: &str| QueueItem { id: id.into(), status: status.into(), ..item() };
        let start = Instant::now();
        let at = |min: u64| start + Duration::from_secs(min * 60);
        let mut known = HashMap::new();
        let mut contacts = |state: &str, from: u64, to: u64| {
            let queue = [torrent("a", state), torrent("b", "downloading"), torrent("", "stalledDL")];
            (from..to).filter(|m| !to_contact(&mut known, &queue, at(*m)).is_empty()).collect::<Vec<_>>()
        };
        assert_eq!(contacts("stalledDL", 0, 200), [5, 35, 95, 155]);
        // It moves for a minute, then is stuck again: no sooner for that.
        assert_eq!(contacts("downloading", 200, 201), [0; 0]);
        assert_eq!(contacts("stalledDL", 201, 220), [215]);
        // An hour and more without trouble: it starts afresh.
        assert_eq!(contacts("downloading", 220, 300), [0; 0]);
        assert_eq!(contacts("metaDL", 300, 340), [305, 335]);
        assert_eq!(contacts("stoppedDL", 340, 500), [0; 0]);

        // Many at once: a few at each reading, each of them once.
        let queue: Vec<_> = (0..50).map(|i| torrent(&format!("t{i}"), "stalledDL")).collect();
        let mut known = HashMap::new();
        assert!(to_contact(&mut known, &queue, at(0)).is_empty());
        let sizes: Vec<_> = (0..4).map(|_| to_contact(&mut known, &queue, at(5)).len()).collect();
        assert_eq!(sizes, [20, 20, 10, 0]);
        // Deleted since: nothing of them stays.
        to_contact(&mut known, &[], at(66));
        assert!(known.is_empty());
    }

    fn item() -> QueueItem {
        QueueItem {
            id: String::new(),
            paused: false,
            priority: crate::clients::Priority::Off,
            name: "t".into(),
            category: None,
            tags: Vec::new(),
            percent: 0,
            size_bytes: 0,
            left_bytes: 0,
            eta_secs: None,
            status: String::new(),
            source: None,
            ratio: None,
            sent_bytes: None,
            up_bps: 0,
        }
    }

    #[test]
    fn two_hours_are_kept_at_every_period() {
        for secs in [1, 2, 5, 10, 30] {
            let mut samples = VecDeque::new();
            for i in 0..4 * 3600 / secs {
                push(&mut samples, Sample { ts: i * secs * 1000, speed_bps: 0, up_bps: None, every: 0 });
            }
            let kept = samples.back().unwrap().ts - samples.front().unwrap().ts;
            assert!(kept >= KEEP_MS - secs * 1000 && kept <= KEEP_MS, "{secs} s: {kept}");
        }
        assert!(CAPACITY * size_of::<Sample>() < 300_000);
    }

    #[tokio::test]
    async fn a_new_period_applies_at_once() {
        let hub = Hub::new(Duration::from_secs(3600));
        // Address refused before anything is sent: the reading fails at once, without network.
        hub.upsert(Instance { base_url: "not an address".into(), ..inst(1, true) });
        let last = || hub.snapshot(1).unwrap().at;
        let moves = async |limit: u64| {
            let before = last();
            for _ in 0..limit / 5 {
                tokio::time::sleep(Duration::from_millis(5)).await;
                if last() != before {
                    return true;
                }
            }
            false
        };
        assert!(last() > 0 || moves(2000).await, "a first reading right away");
        assert!(!moves(100).await, "then one per hour");
        hub.set_poll(Duration::from_millis(20));
        assert!(moves(2000).await && moves(2000).await, "then every 20 ms, without restarting");
        hub.record(1, Ok(status(1)));
        assert_eq!(hub.samples_since(1, None).unwrap()[0].every, 20);
    }

    #[tokio::test]
    async fn readings_survive_a_restart() {
        let store = Store::in_memory(&[0; 32]).unwrap();
        let new = |url: &str| crate::store::NewInstance {
            kind: Kind::Sabnzbd,
            name: "t".into(),
            base_url: url.into(),
            username: None,
            secret: Some("k".into()),
            enabled: false,
            disk_bytes: None,
        };
        let id = store.create(new("http://one")).unwrap();
        let start = || {
            let hub = Hub::new(Duration::from_secs(5));
            hub.upsert(store.get(id).unwrap().unwrap());
            hub
        };
        let speeds = |hub: &Hub| hub.samples_since(id, None).unwrap().iter().map(|s| s.speed_bps).collect::<Vec<_>>();
        // Two readings can fall in the same millisecond.
        let read = async |hub: &Hub, speed| {
            tokio::time::sleep(Duration::from_millis(2)).await;
            hub.record(id, Ok(status(speed)));
        };

        let hub = start();
        read(&hub, 1).await;
        hub.save(&store).unwrap();
        read(&hub, 2).await;
        hub.save(&store).unwrap();
        hub.save(&store).unwrap();
        read(&hub, 3).await;

        // Killed before it could save the last one. One reading comes in before the old ones are back.
        let hub = start();
        read(&hub, 4).await;
        hub.restore(id, &store).unwrap();
        assert_eq!(speeds(&hub), [1, 2, 4]);
        hub.save(&store).unwrap();
        let hub = start();
        hub.restore(id, &store).unwrap();
        assert_eq!(speeds(&hub), [1, 2, 4]);

        // Another address: the readings of the first one are not those of this one.
        store.update(id, new("http://two")).unwrap();
        hub.upsert(store.get(id).unwrap().unwrap());
        read(&hub, 5).await;
        hub.save(&store).unwrap();
        let hub = start();
        hub.restore(id, &store).unwrap();
        assert_eq!(speeds(&hub), [5]);
    }

    #[tokio::test]
    async fn since_is_exclusive() {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(inst(1, false));
        hub.record(1, Ok(status(1)));
        let first = hub.samples_since(1, None).unwrap()[0].ts;
        assert!(hub.samples_since(1, Some(first)).unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_outage_is_logged_once_per_cause() {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(inst(1, false));
        // Would this reading be written to the log?
        let logged = |why: &'static str| {
            let err = anyhow::anyhow!(why);
            let news = is_news(hub.snapshot(1).unwrap().last_error.as_deref(), &err);
            hub.record(1, Err(err));
            news
        };
        let outage = ["refused", "refused", "refused", "timed out", "timed out"].map(logged);
        assert_eq!(outage, [true, false, false, true, false]);
        hub.record(1, Ok(status(1)));
        assert!(logged("refused"), "a new outage");
    }

    #[tokio::test]
    async fn error_marks_offline_without_point() {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(inst(1, false));
        hub.record(1, Ok(status(5)));
        hub.record(1, Err(anyhow::anyhow!("boom")));
        let s = hub.snapshot(1).unwrap();
        assert!(!s.online);
        assert_eq!(s.last_error.unwrap().to_string(), "boom");
        assert_eq!(hub.samples_since(1, None).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_unreadable_secret_is_an_error_on_screen_and_is_never_sent() {
        let hub = Hub::new(Duration::from_secs(3600));
        let unreadable = Instance { secret: String::new(), ..inst(1, true) };
        hub.upsert(unreadable.clone());
        let s = hub.snapshot(1).unwrap();
        assert!(!s.online && s.at > 0, "offline, not still connecting");
        assert!(s.last_error.unwrap().to_string().contains("can't decrypt the secret"));
        assert!(!hub.is_running(1));
        assert!(hub.client(&unreadable).is_err(), "no action either");
    }

    #[tokio::test]
    async fn remove_stops_poller() {
        let hub = Hub::new(Duration::from_millis(10));
        hub.upsert(inst(1, true));
        assert!(hub.is_running(1));
        hub.remove(1);
        assert!(hub.snapshot(1).is_none());
        assert!(!hub.record(1, Ok(status(1))));
    }

    #[tokio::test]
    async fn url_change_clears_history() {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(inst(1, false));
        hub.record(1, Ok(status(1)));
        hub.upsert(inst(1, false));
        assert_eq!(hub.samples_since(1, None).unwrap().len(), 1, "same URL: kept");
        let mut changed = inst(1, false);
        changed.base_url = "http://other".into();
        hub.upsert(changed);
        assert!(hub.samples_since(1, None).unwrap().is_empty());
    }

    fn ended(id: &str, status: &str) -> HistoryItem {
        HistoryItem {
            id: id.into(),
            name: format!("Demo.{id}"),
            category: None,
            tags: vec![],
            size_bytes: 0,
            completed_at: 0,
            status: status.into(),
            duration_secs: None,
            postproc_secs: None,
            fail_message: None,
            source: None,
        }
    }

    #[test]
    fn only_new_ends_are_announced_once() {
        let mut known = None;
        // What had already ended when the page opened: nothing.
        assert!(newly_ended(&mut known, &[ended("a", "Completed"), ended("b", "Failed")]).is_empty());
        // Unpacking is not an end yet; the next list ends it, and a failure is announced too.
        let unpacking = [ended("c", "Extracting"), ended("a", "Completed"), ended("b", "Failed")];
        assert!(newly_ended(&mut known, &unpacking).is_empty());
        let next = [ended("d", "Failed"), ended("c", "Completed"), ended("a", "Completed"), ended("b", "Failed")];
        assert_eq!(newly_ended(&mut known, &next), [("Demo.d".to_string(), false), ("Demo.c".to_string(), true)]);
        // The same list again: no duplicate. An item without a usable id is never announced.
        assert!(newly_ended(&mut known, &next).is_empty());
        assert!(newly_ended(&mut known, &[ended("", "Completed")]).is_empty());
    }

    #[test]
    fn an_old_end_that_takes_the_place_of_a_deleted_one_is_not_announced() {
        let at = |n: i64| HistoryItem { completed_at: n, ..ended(&n.to_string(), "Completed") };
        let list = |newest: i64, without: &[i64]| -> Vec<HistoryItem> {
            (1..=newest).rev().filter(|n| !without.contains(n)).take(RECENT as usize).map(at).collect()
        };
        let mut seen = None;
        newly_ended(&mut seen, &list(30, &[]));
        assert!(newly_ended(&mut seen, &list(30, &[28, 29])).is_empty());
        // At the same time as a real end: only that one.
        assert_eq!(newly_ended(&mut seen, &list(31, &[27, 28, 29])), [("Demo.31".to_string(), true)]);
        // A list that is not full hides nothing: whatever its date, what comes is new.
        let mut seen = None;
        newly_ended(&mut seen, &[at(5)]);
        assert_eq!(newly_ended(&mut seen, &[at(5), at(4)]).len(), 1);
    }

    #[test]
    fn a_removed_instance_takes_its_ends_with_it() {
        let hub = Hub::new(Duration::from_secs(5));
        hub.announce(1, vec![("Demo.Gone".into(), true)]);
        hub.announce(2, vec![("Demo.Kept".into(), true)]);
        hub.remove(1);
        let (last, list) = hub.ends_after(Some(0));
        assert_eq!((last, list.len(), list[0].name.as_str()), (2, 1, "Demo.Kept"));
    }

    #[test]
    fn pages_get_the_ends_after_the_last_they_saw() {
        let hub = Hub::new(Duration::from_secs(5));
        assert!(!hub.watched());
        hub.watch_ends();
        assert!(hub.watched());
        // A page that just opened gets the number of the last end, and nothing else.
        hub.announce(1, vec![("Demo.Old".into(), true)]);
        assert_eq!(hub.ends_after(None), (1, vec![]));
        hub.announce(2, vec![("Demo.New".into(), false)]);
        let (last, list) = hub.ends_after(Some(1));
        assert_eq!(
            (last, list.len(), list[0].name.as_str(), list[0].instance, list[0].ok),
            (2, 1, "Demo.New", 2, false)
        );
        assert!(hub.ends_after(Some(2)).1.is_empty());
        // The oldest are forgotten past the cap.
        hub.announce(1, (0..ENDS_KEPT).map(|i| (format!("Demo.{i}"), true)).collect());
        let (last, list) = hub.ends_after(Some(0));
        assert_eq!((last, list.len(), list[0].seq), (2 + ENDS_KEPT as u64, ENDS_KEPT, 3));
    }
}

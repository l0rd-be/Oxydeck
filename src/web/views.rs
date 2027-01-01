//! View models (askama templates), and values formatted in the language of the request.
use std::collections::HashSet;

use askama::Template;

use super::account::{Accent, Me};
use super::pages::QueueQuery;
use crate::authz::{Access, Action, Role};
use crate::clients::files;
use crate::clients::{HistoryItem, Level, Limit, Priority, QUEUE_MAX, QueueItem, Status};
use crate::hub::Snapshot;
use crate::i18n::{Lang, lang, t, tn, told};
use crate::indexers::{App, Filter, Found, Order, Search, Source, Topic};
use crate::options::{self, Thresholds};
use crate::releases::{self, Release};
use crate::store::{Instance, Kind};
use crate::units::{self, decimal};
use crate::webhook::Webhook;

pub fn fmt_bytes(b: u64) -> String {
    units::current().bytes(b)
}

pub fn fmt_speed(bps: u64) -> String {
    units::current().speed(bps)
}

pub fn fmt_duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    match () {
        _ if d > 0 => t!("{0} d {1} h", d, h),
        _ if h > 0 => t!("{0} h {1}", h, format!("{m:02}")),
        _ if m > 0 => t!("{0} min {1}", m, format!("{s:02}")),
        _ => t!("{0} s", s),
    }
}

/// Value ready to display. Missing or zero, it is a dash, read as "no value" by screen readers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Value(Option<String>);

/// Its content always comes from our formatting functions, never from typed text.
impl askama::filters::HtmlSafe for Value {}

impl Value {
    pub const NONE: Value = Value(None);

    fn new(v: impl Into<Option<u64>>, format: fn(u64) -> String) -> Self {
        Value(v.into().filter(|v| *v > 0).map(format))
    }

    /// Zero included: a full disk is information.
    fn with_zero(v: Option<u64>, format: fn(u64) -> String) -> Self {
        Value(v.map(format))
    }

    pub fn is_none(&self) -> bool {
        self.0.is_none()
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.0 {
            Some(text) => f.write_str(text),
            None => write!(f, r#"<span role="img" aria-label="{}">—</span>"#, t!("no value")),
        }
    }
}

fn count(n: u64) -> String {
    n.to_string()
}

pub fn fmt_limit(l: &Limit) -> String {
    match l {
        Limit::None => t!("none"),
        Limit::Bps(b) => fmt_speed(*b),
        Limit::Percent(p) => t!("{0}%", p),
    }
}

/// Appearance chosen in the settings, set on `<html>` by the server: no flash on load.
pub struct Look {
    pub theme: &'static str,
    pub accent: Accent,
}

impl Look {
    /// Attributes of `<html>`. Nothing comes from typed text: a known theme and name, and a `#rrggbb` colour.
    pub fn attrs(&self) -> String {
        format!(
            r#"data-theme="{}" data-accent="{}" style="--pick: {}""#,
            self.theme, self.accent.name, self.accent.pick
        )
    }

    /// For `<meta name="color-scheme">`, read before the stylesheet.
    pub fn scheme(&self) -> &'static str {
        if self.theme == "system" { "light dark" } else { self.theme }
    }
}

/// Instance in the side menu.
pub struct NavInstance {
    pub id: i64,
    pub name: String,
    pub state: &'static str,
    pub state_label: String,
}

pub struct Nav {
    pub active: &'static str,
    /// Instance whose page is open, 0 otherwise.
    pub instance: i64,
    pub instances: Vec<NavInstance>,
    /// Prowlarr or Jackett is set, and this account can add a download.
    pub search: bool,
    pub me: Me,
    pub look: Look,
    pub repository: String,
    pub update: Option<OwnUpdate>,
}

/// New Oxydeck version.
pub struct OwnUpdate {
    pub version: String,
    /// As displayed: a made-up version says so.
    pub label: String,
    /// Release notes, on GitHub.
    pub url: String,
}

/// State of an instance: key for the colours, and label. "online" is the normal state, which screens do not spell out.
pub fn state_of(inst: &Instance, snap: &Snapshot) -> (&'static str, String) {
    let Some(st) = snap.status.as_ref().filter(|_| snap.online && inst.enabled) else {
        return match () {
            _ if !inst.enabled => ("off", t!("disabled")),
            _ if snap.at == 0 => ("pending", t!("connecting…")),
            _ => ("error", t!("offline")),
        };
    };
    match &st.pause_left {
        Some(left) if st.paused => ("paused", t!("paused ({0})", left)),
        _ if st.paused => ("paused", t!("paused")),
        _ => ("online", t!("online")),
    }
}

pub struct CardView {
    pub id: i64,
    pub name: String,
    pub kind: &'static str,
    pub is_qbit: bool,
    pub up: Value,
    pub up_limit: Value,
    pub up_limited: bool,
    /// Which pair of limits is in force; `None` where there is only one.
    pub alt_limits: Option<bool>,
    /// The values of the alternative pair while it is not in force, download then upload.
    pub alt_pair: Option<(String, String)>,
    pub state: &'static str,
    pub state_label: String,
    pub speed: Value,
    pub eta: Value,
    pub free: Value,
    pub disk_alert: Option<DiskAlert>,
    pub queue: Value,
    /// Share of the queue already received, in percent.
    pub progress: Option<u64>,
    pub idle: bool,
    pub limit: Value,
    pub limited: bool,
    pub paused: bool,
    pub error: Option<String>,
    /// Installed version, as the software reports it; empty if unknown.
    pub version: String,
    /// Published version, if newer.
    pub update: Option<Release>,
    pub up_to_date: bool,
    /// The account may pause and set limits here.
    pub can_control: bool,
    /// Warnings waiting in SABnzbd, 0 for an account that may not read them.
    pub warnings: u32,
}

impl CardView {
    /// The name of the table of its downloads: torrents have more columns.
    pub fn columns(&self) -> &'static str {
        if self.is_qbit { "torrents" } else { "queue" }
    }

    /// Of the title of the categories: a torrent has tags beside its own.
    pub fn chips(&self) -> &'static str {
        if self.is_qbit { "chips tagged" } else { "chips" }
    }

    pub fn said_warnings(&self) -> String {
        tn!(self.warnings, "{0} warning|{0} warnings", self.warnings)
    }

    /// Limit forms: (direction, title). The direction is also the icon name. SABnzbd sends nothing.
    pub fn limit_forms(&self) -> Vec<(&'static str, String)> {
        let mut forms = vec![("down", t!("DL limit"))];
        if self.is_qbit {
            forms.push(("up", t!("UP limit")));
        }
        forms
    }

    /// Attributes of a link to a page of its torrents. It replaces the address without adding to the browser's history, so
    /// that Back leaves the page, and cuts short a refresh of what was shown until then.
    pub fn shown(&self, query: impl std::fmt::Display) -> String {
        let url = format!("/instances/{}?{query}", self.id);
        if self.state == "off" {
            // Nothing refreshes itself there: a plain link.
            return format!(r#"href="{url}""#);
        }
        let live = r##"hx-replace-url="true" hx-include="unset" hx-sync="#queue:replace""##;
        format!(r#"href="{url}" hx-get="{url}" {live}"#)
    }

    pub fn new(inst: &Instance, snap: Option<Snapshot>, latest: Option<Release>) -> Self {
        let snap = snap.unwrap_or_default();
        let st = snap.status.as_deref();
        // Offline, the last polled figures no longer mean anything.
        let live = st.filter(|_| snap.online);
        let version = st.map(|s| s.version.clone()).unwrap_or_default();
        let newer = latest.as_ref().and_then(|r| releases::is_newer(&r.version, &version));
        let paused = st.is_some_and(|s| s.paused);
        let (state, state_label) = state_of(inst, &snap);
        CardView {
            id: inst.id,
            name: inst.name.clone(),
            kind: inst.kind.label(),
            is_qbit: inst.kind == Kind::Qbittorrent,
            up: Value::new(live.and_then(|s| s.up_bps), fmt_speed),
            up_limit: Value(st.and_then(|s| s.up_limit.as_ref()).map(fmt_limit)),
            alt_limits: st.and_then(|s| s.alt_limits),
            alt_pair: st.and_then(|s| s.alt_pair.as_ref()).map(|(down, up)| (fmt_limit(down), fmt_limit(up))),
            up_limited: st.and_then(|s| s.up_limit.as_ref()).is_some_and(|l| *l != Limit::None),
            state,
            state_label,
            speed: Value::new(live.map(|s| s.speed_bps), fmt_speed),
            eta: Value::new(live.and_then(time_left), fmt_duration),
            free: Value::with_zero(live.and_then(|s| s.free_bytes), fmt_bytes),
            disk_alert: live.and_then(|s| DiskView::of(inst, s).alert),
            queue: Value::new(live.map(|s| s.queue_count.into()), count),
            progress: live.and_then(progress),
            idle: inst.enabled && live.is_some_and(is_idle),
            limit: Value(st.map(|s| fmt_limit(&s.limit))),
            limited: st.is_some_and(|s| s.limit != Limit::None),
            paused,
            error: snap.last_error.filter(|_| !snap.online).map(|e| told(&e)),
            version,
            update: latest.filter(|_| newer == Some(true)),
            up_to_date: newer == Some(false),
            can_control: false,
            warnings: 0,
        }
    }
}

/// Stop of the priority gauge.
pub struct Stop {
    /// Empty: the one it is on, nothing to ask.
    pub action: &'static str,
    /// Its color, in app.css.
    pub level: &'static str,
    pub icon: &'static str,
    pub label: String,
}

/// Priority button and its gauge, without stops if there is no order to change.
pub struct Rank {
    pub title: String,
    pub label: String,
    /// From the lowest to the highest.
    pub stops: Vec<Stop>,
    /// The stop it is on, starting at 1.
    pub now: usize,
}

impl Rank {
    /// Nothing for a complete torrent.
    fn new(q: &QueueItem, count: u32) -> Option<Self> {
        let stop = |action, level, icon, label| Stop { action, level, icon, label };
        let (mut stops, now) = match q.priority {
            Priority::Done => return None,
            Priority::Off => {
                let off = t!("Queueing is off in qBittorrent");
                return Some(Rank { title: off.clone(), label: off, stops: vec![], now: 0 });
            }
            Priority::Level(level) => (
                vec![
                    stop("low", "low", "arrow-big-down", t!("Low")),
                    stop("normal", "mid", "equal", t!("Normal")),
                    stop("high", "high", "arrow-big-up", t!("High")),
                    stop("force", "max", "arrow-big-up-lines", t!("Force")),
                ],
                match level {
                    Level::Low => 1,
                    Level::Normal => 2,
                    Level::High => 3,
                    Level::Force => 4,
                },
            ),
            // qBittorrent has no levels, only a place: last, first, or in between, one step away from either end.
            Priority::Place(place) => {
                let (first, last) = (place <= 1, place >= u64::from(count));
                let mut stops = vec![
                    stop("bottom", "min", "arrow-big-down-lines", t!("Minimal")),
                    stop(if first { "down" } else { "up" }, "mid", "equal", t!("Normal")),
                    stop("top", "max", "arrow-big-up-lines", t!("Maximal")),
                ];
                // Nothing stands between two torrents, and one alone has no order.
                match count {
                    0 | 1 => drop(stops.drain(..2)),
                    2 => drop(stops.remove(1)),
                    _ => {}
                }
                let now = if first {
                    stops.len()
                } else if last {
                    1
                } else {
                    2
                };
                (stops, now)
            }
        };
        let current = &mut stops[now - 1];
        current.action = "";
        Some(Rank {
            title: t!("Priority: {0}", current.label),
            label: t!("Priority of {0}: {1}", q.name, current.label),
            stops,
            now,
        })
    }

    fn current(&self) -> Option<&Stop> {
        self.stops.get(self.now.checked_sub(1)?)
    }
}

/// Category and tags of a download (`labels.html`).
pub struct Labels {
    /// To tell apart the lists open in the page.
    pub id: String,
    pub category: String,
    /// The first tags, written on the line.
    pub shown: Vec<String>,
    /// The following ones, behind "+N".
    pub more: usize,
    /// All of them, for the full list.
    pub tags: Vec<String>,
}

/// A tag as written in the page: 15 characters at most. Its whole name is in its tooltip.
pub fn short_tag(tag: &str) -> String {
    const MAX: usize = 15;
    if tag.chars().count() <= MAX {
        return tag.to_string();
    }
    let start: String = tag.chars().take(MAX - 1).collect();
    format!("{}…", start.trim_end())
}

impl Labels {
    const SHOWN: usize = 2;

    fn new(id: String, category: &Option<String>, tags: &[String]) -> Self {
        let shown: Vec<_> = tags.iter().take(Self::SHOWN).cloned().collect();
        Labels {
            id,
            category: category.clone().unwrap_or_default(),
            more: tags.len() - shown.len(),
            shown,
            tags: tags.to_vec(),
        }
    }

    pub fn list(&self) -> String {
        self.tags.join(", ")
    }
}

/// State of a download or a torrent, in words. One that Oxydeck does not know keeps the raw word of the software.
fn state_label(raw: &str) -> String {
    match raw {
        "downloading" | "forcedDL" | "Downloading" => t!("Downloading"),
        "stalledDL" => t!("Waiting for data"),
        "metaDL" | "forcedMetaDL" => t!("Fetching metadata"),
        "queuedDL" | "queuedUP" | "Queued" => t!("Queued"),
        // Without anyone to send to, it still seeds.
        "uploading" | "forcedUP" | "stalledUP" => t!("Seeding"),
        "pausedDL" | "pausedUP" | "stoppedDL" | "stoppedUP" | "Paused" => t!("[[torrents]] Paused"),
        "checkingDL" | "checkingUP" | "checkingResumeData" | "Checking" | "QuickCheck" | "Verifying" => t!("Checking"),
        "moving" | "Moving" => t!("Moving"),
        "error" => t!("[[torrents]] Error"),
        "missingFiles" => t!("Missing files"),
        "Grabbing" => t!("Fetching the NZB"),
        "Fetching" => t!("Fetching repair files"),
        "Propagating" => t!("Waiting for propagation"),
        "Repairing" => t!("Repairing"),
        "Extracting" => t!("Extracting"),
        "Running" => t!("Running a script"),
        _ => raw.to_string(),
    }
}

pub struct QueueRow {
    /// Empty: no action possible.
    pub id: String,
    pub paused: bool,
    pub rank: Option<Rank>,
    pub name: String,
    pub labels: Labels,
    pub percent: u8,
    pub size: Value,
    /// Received so far, beside the size: the same way round as the progress bar.
    pub done: Value,
    pub eta: Value,
    pub status: String,
    /// Its data is being checked: `percent` is then what was checked, not what was received.
    pub checking: bool,
    /// Name of its priority, to follow the status.
    pub level: Option<String>,
    /// Host of its tracker, empty if unknown.
    pub source: String,
    pub ratio: Value,
    pub sent: Value,
    /// Upload speed, while it seeds.
    pub up: Value,
}

impl QueueRow {
    pub fn new(q: &QueueItem, count: u32) -> Self {
        let rank = Rank::new(q, count);
        let level = rank.as_ref().and_then(Rank::current).map(|s| s.label.to_lowercase());
        QueueRow {
            id: q.id.clone(),
            paused: q.paused,
            rank,
            name: q.name.clone(),
            labels: Labels::new(q.id.clone(), &q.category, &q.tags),
            percent: q.percent,
            size: Value::new(q.size_bytes, fmt_bytes),
            done: Value::with_zero(Some(q.size_bytes.saturating_sub(q.left_bytes)), fmt_bytes),
            eta: Value::new(q.eta_secs, fmt_duration),
            status: state_label(&q.status),
            checking: q.status.starts_with("checking"),
            level,
            source: q.source.clone().unwrap_or_default(),
            ratio: Value(q.ratio.map(|r| if r < 0.0 { "∞".into() } else { decimal(r) })),
            sent: Value::with_zero(q.sent_bytes, fmt_bytes),
            up: Value::new(q.up_bps, fmt_speed),
        }
    }
}

/// Choice of the torrents to show.
pub struct QueueFilter {
    pub show: &'static str,
    /// In place of the label on a narrow page, where all of them fit on one line. Empty: the label stays.
    pub icon: &'static str,
    pub label: String,
    pub count: usize,
}

/// Filter of a column: the values found in the torrents, of which several can be chosen.
pub struct ColumnFilter {
    /// Its name in the address.
    pub key: &'static str,
    pub label: String,
    pub choices: Vec<Choice>,
}

impl ColumnFilter {
    /// The choices in force.
    pub fn chosen(&self) -> impl Iterator<Item = &Choice> {
        self.choices.iter().filter(|c| c.current)
    }

    /// A choice as written in the page.
    pub fn short(&self, label: &str) -> String {
        if self.key == "tag" && label != t!("No tag") { short_tag(label) } else { label.to_string() }
    }
}

pub struct Choice {
    pub label: String,
    pub current: bool,
    /// What touching it asks for, as in `QueueQuery`: it joins the others in force, or leaves them.
    pub toggled: String,
}

impl ColumnFilter {
    /// `found`: the value of each torrent, empty when it has none.
    fn new(key: &'static str, label: String, none: String, asked: &str, found: impl Iterator<Item = String>) -> Self {
        let mut names: Vec<String> = found.collect::<HashSet<_>>().into_iter().collect();
        // Those chosen stay offered, even once no torrent has them.
        let asked: Vec<&str> = asked_values(asked).collect();
        for name in &asked {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
        names.sort_by_cached_key(|n| (n.is_empty(), n.to_lowercase(), n.clone()));
        let choice = |name: String| {
            let current = asked.contains(&name.as_str());
            let mut then: Vec<&str> = asked.iter().copied().filter(|n| *n != name).collect();
            if !current {
                then.push(&name);
            }
            let toggled = then.iter().map(|n| format!("={n}")).collect::<Vec<_>>().join(",");
            Choice { current, toggled, label: if name.is_empty() { none.clone() } else { name } }
        };
        let choices = names.into_iter().map(choice).collect();
        ColumnFilter { key, label, choices }
    }
}

/// The values of a filter of `QueueQuery`. A comma alone belongs to a name: only ",=" separates.
fn asked_values(asked: &str) -> impl Iterator<Item = &str> {
    asked.strip_prefix('=').into_iter().flat_map(|names| names.split(",="))
}

/// Whether a value answers a filter of `QueueQuery`: it is one of those chosen, or none is.
fn chosen(asked: &str, value: &str) -> bool {
    !asked.starts_with('=') || asked_values(asked).any(|name| name == value)
}

/// A page of the queue, or of the torrents: those to download, in their order, then those that seed, then the paused ones.
pub struct QueueList {
    /// Empty for SABnzbd, and without any torrent.
    pub filters: Vec<QueueFilter>,
    /// Those with something to choose from.
    pub columns: Vec<ColumnFilter>,
    /// The filter in force.
    pub show: &'static str,
    pub asked: QueueQuery,
    pub rows: Vec<QueueRow>,
    pub page: usize,
    pub pages: usize,
}

impl QueueList {
    pub fn new(inst: &Instance, s: &Status, q: &QueueQuery) -> Self {
        let torrents = inst.kind == Kind::Qbittorrent;
        let asked = if torrents { q.clone() } else { QueueQuery::default() };
        let category = |i: &QueueItem| i.category.clone().unwrap_or_default();
        let source = |i: &QueueItem| i.source.clone().unwrap_or_default();
        let tags = |i: &QueueItem| if i.tags.is_empty() { vec![String::new()] } else { i.tags.clone() };
        let name = asked.q.trim().to_lowercase();
        let wanted = |i: &&QueueItem| {
            (name.is_empty() || i.name.to_lowercase().contains(&name))
                && chosen(&asked.cat, &category(i))
                && chosen(&asked.from, &source(i))
                && tags(i).iter().any(|t| chosen(&asked.tag, t))
                && chosen(&asked.state, &state_label(&i.status))
        };
        // The queue of SABnzbd keeps its order, whatever is paused in it.
        let (paused, left): (Vec<_>, Vec<_>) = s.queue.iter().filter(wanted).partition(|q| torrents && q.paused);
        let (stopped, seeding): (Vec<_>, Vec<_>) = s.complete.iter().filter(wanted).partition(|q| q.paused);
        let paused = [paused, stopped].concat();
        let (mut filters, mut columns) = (vec![], vec![]);
        if torrents && !(s.queue.is_empty() && s.complete.is_empty()) {
            let count = left.len() + seeding.len() + paused.len();
            filters = vec![
                QueueFilter { show: "all", icon: "", label: t!("[[torrents]] All"), count },
                QueueFilter { show: "downloading", icon: "down", label: t!("Downloading"), count: left.len() },
                QueueFilter { show: "seeding", icon: "up", label: t!("Seeding"), count: seeding.len() },
                QueueFilter { show: "paused", icon: "pause", label: t!("[[torrents]] Paused"), count: paused.len() },
            ];
            let all = || s.queue.iter().chain(&s.complete);
            let status = |i: &QueueItem| state_label(&i.status);
            columns = vec![
                ColumnFilter::new("cat", t!("Category"), t!("No category"), &asked.cat, all().map(category)),
                ColumnFilter::new("tag", t!("Tag"), t!("No tag"), &asked.tag, all().flat_map(tags)),
                ColumnFilter::new("from", t!("Tracker"), t!("No tracker"), &asked.from, all().map(source)),
                ColumnFilter::new("state", t!("Status"), String::new(), &asked.state, all().map(status)),
            ];
            columns.retain(|c| c.choices.len() > 1 || c.chosen().next().is_some());
            // The states that have a list of their own are not offered twice.
            let lists: Vec<_> = filters.iter().map(|f| f.label.as_str()).collect();
            for c in columns.iter_mut().filter(|c| c.key == "state") {
                c.choices.retain(|o| o.current || !lists.contains(&o.label.as_str()));
            }
            columns.retain(|c| !c.choices.is_empty());
        }
        // Kept even without any torrent to show: they may be back at the next reading.
        let known = ["downloading", "seeding", "paused"].into_iter().find(|show| *show == q.show);
        let show = known.filter(|_| torrents).unwrap_or("all");
        let list = match show {
            "downloading" => left,
            "seeding" => seeding,
            "paused" => paused,
            _ => [left, seeding, paused].concat(),
        };
        // Beyond the last page, as when its torrents are gone: the last one.
        let pages = list.len().div_ceil(QUEUE_MAX).max(1);
        let page = q.page.parse().unwrap_or(1).clamp(1, pages);
        let shown = list.into_iter().skip((page - 1) * QUEUE_MAX).take(QUEUE_MAX);
        let rows = shown.map(|q| QueueRow::new(q, s.queue_count)).collect();
        QueueList { filters, columns, show, asked, rows, page, pages }
    }

    /// How many choices are in force.
    pub fn chosen(&self) -> usize {
        self.columns.iter().map(|c| c.chosen().count()).sum()
    }

    /// The same torrents, another page.
    pub fn at(&self, page: usize) -> String {
        self.asked.address(self.show, page)
    }

    /// Another of the lists, with the same filters.
    pub fn list(&self, show: &str) -> String {
        self.asked.address(show, 1)
    }

    /// Other choices in a column; empty: none.
    pub fn choose(&self, key: &str, value: &str) -> String {
        let mut asked = self.asked.clone();
        match key {
            "cat" => asked.cat = value.into(),
            "tag" => asked.tag = value.into(),
            "from" => asked.from = value.into(),
            _ => asked.state = value.into(),
        }
        asked.address(self.show, 1)
    }

    pub fn unfiltered(&self) -> String {
        QueueQuery::default().address(self.show, 1)
    }
}

/// A download that SABnzbd has finished with.
pub struct HistoryRow {
    pub name: String,
    pub labels: Labels,
    pub size: Value,
    pub completed_ms: i64,
    pub status: String,
    pub status_class: &'static str,
    pub duration: Value,
    pub postproc: String,
    pub fail: String,
    /// Host of its indexer, empty if unknown.
    pub source: String,
    /// Identifier within the software.
    pub id: String,
    /// It failed, and the account may control the instance.
    pub retry: bool,
}

impl HistoryRow {
    /// `n`: position in the list, to tell the page's rows apart.
    pub fn new(h: &HistoryItem, n: usize, control: bool) -> Self {
        let (status_class, status) = match h.outcome() {
            Some(true) => ("ok", t!("finished")),
            Some(false) => ("bad", t!("failed")),
            None => ("neutral", state_label(&h.status).to_lowercase()),
        };
        HistoryRow {
            name: h.name.clone(),
            labels: Labels::new(format!("ended-{n}"), &h.category, &h.tags),
            size: Value::new(h.size_bytes, fmt_bytes),
            completed_ms: h.completed_at * 1000,
            status,
            status_class,
            duration: Value::new(h.duration_secs, fmt_duration),
            postproc: h.postproc_secs.map_or_else(String::new, |s| t!("post-processing {0}", fmt_duration(s))),
            fail: h.fail_message.clone().unwrap_or_default(),
            source: h.source.clone().unwrap_or_default(),
            id: h.id.clone(),
            retry: control && !h.id.is_empty() && h.outcome() == Some(false),
        }
    }
}

#[derive(Template)]
#[template(path = "login.html")]
pub struct LoginPage {
    pub error: Option<String>,
    pub username: String,
    pub remember: bool,
    /// Name of the OpenID Connect provider, if this login is offered.
    pub sso: Option<String>,
    pub look: Look,
    /// SSO failure, shown under its button: the local form stays usable.
    pub sso_error: Option<String>,
}

/// Seconds until the queue is received, at the speed of the moment. The software's own figure is not used when the
/// whole queue is known: qBittorrent's only counts the torrents being received, not those that wait.
/// Connected, with nothing going on and nothing to do.
fn is_idle(s: &Status) -> bool {
    !s.paused && s.speed_bps == 0 && s.up_bps.unwrap_or(0) == 0 && s.queue_count == 0
}

/// How much of the queue is received, in percent. Nothing without a queue, or for one too long to be read whole.
fn progress(s: &Status) -> Option<u64> {
    let size: u64 = s.queue.iter().map(|q| q.size_bytes).sum();
    let whole = s.queue.len() >= s.queue_count as usize;
    (whole && size > 0).then(|| size.saturating_sub(s.left()?).checked_mul(100).map(|n| n / size))?
}

pub fn time_left(s: &Status) -> Option<u64> {
    if s.paused || s.speed_bps == 0 {
        return None;
    }
    if s.queue.len() < s.queue_count as usize {
        return s.eta_secs.filter(|secs| *secs > 0);
    }
    let left: u64 = s.queue.iter().map(|q| q.left_bytes).sum();
    (left > 0).then(|| left.div_ceil(s.speed_bps))
}

/// Disk nearly full, according to the settings' thresholds. The text and icon say so as much as the colour.
#[derive(Debug, PartialEq)]
pub struct DiskAlert {
    pub level: &'static str,
    pub icon: &'static str,
    pub label: String,
}

impl DiskAlert {
    /// On the displayed, rounded share: the screen never shows "15 %" without an alert at a threshold of 15.
    fn new(free_percent: u64) -> Option<Self> {
        let Thresholds { warning, critical } = options::current().disk;
        match free_percent {
            p if p <= critical.into() => {
                Some(DiskAlert { level: "critical", icon: "alert-octagon", label: t!("Disk almost full") })
            }
            p if p <= warning.into() => {
                Some(DiskAlert { level: "warning", icon: "alert-triangle", label: t!("Low disk space") })
            }
            _ => None,
        }
    }
}

/// Disk space of an instance. Without the disk size, only the free space is given.
#[derive(Default)]
pub struct DiskView {
    pub free: Value,
    /// Never without the disk size.
    pub alert: Option<DiskAlert>,
    pub pie: Option<Pie>,
    /// No pie for lack of a typed size, or because it is wrong: what the link to the setting offers.
    pub size_link: Option<String>,
    /// Only on the page of the instance, and only when the whole queue is known.
    pub queue: Option<QueueFit>,
}

/// What the queue still has to receive, against the free space: does it fit?
pub struct QueueFit {
    pub left: Value,
    /// Share of the free space it takes, 100 at most.
    pub percent: u64,
    pub over: bool,
    /// What stays free if it fits.
    pub stays: Value,
    /// The disk will cross a threshold, or will not hold it all: said on the figure, in its colour.
    pub alert: Option<DiskAlert>,
    /// Used share of the disk, in percent: now, then once everything is received. Only with a pie of the disk.
    pub used: Option<(u64, u64)>,
}

impl QueueFit {
    fn new(free: Option<u64>, left: u64) -> Option<Self> {
        let free = free.filter(|_| left > 0)?;
        let percent = if left >= free { 100 } else { (left * 100).div_ceil(free) };
        Some(QueueFit {
            left: Value::new(left, fmt_bytes),
            percent,
            over: left > free,
            stays: Value::NONE,
            alert: None,
            used: None,
        })
    }

    /// On a disk of a known size. The same test as the pie of the disk: no size, or a wrong one, no share.
    fn on(self, free: u64, left: u64, total: u64) -> Self {
        if total == 0 || free > total {
            return self;
        }
        let stays = free.saturating_sub(left);
        let then = Pie::new(stays, total);
        let alert = if left > free {
            let label = t!("{0} missing: the queue does not fit", fmt_bytes(left - free));
            Some(DiskAlert { level: "critical", icon: "alert-octagon", label })
        } else {
            // The name of the alert alone would say less than the figures beside it: what will be left comes with it.
            DiskAlert::new(then.free_percent).map(|a| {
                let left =
                    format!("{} ({})", t!("{0} will stay free", fmt_bytes(stays)), t!("{0}%", then.free_percent));
                DiskAlert { label: t!("{0}: {1}", a.label, left), ..a }
            })
        };
        QueueFit {
            stays: Value::new(stays, fmt_bytes),
            alert,
            used: Some((Pie::new(free, total).used_percent, then.used_percent)),
            ..self
        }
    }
}

pub struct Pie {
    pub used: Value,
    pub total: Value,
    pub used_percent: u64,
    pub free_percent: u64,
    /// Free share, in a 32 box: SVG path starting at the top, clockwise.
    pub slice: String,
    /// Percentages, on their slices or, too thin for it, just outside next to them.
    pub labels: Vec<PieLabel>,
}

/// A percentage written on its slice, centred on (x, y) in the 32 box.
pub struct PieLabel {
    pub x: String,
    pub y: String,
    pub text: String,
    /// `free` or `used`: the slice it sits on, which sets its colour; `out` beside the pie.
    pub on: &'static str,
}

/// Size of the percentages, in units of the 32 box: about 13 px on the 8 rem pie.
const LABEL_SIZE: f64 = 3.4;

/// Half width and half height of a label's box, its width estimated from its characters.
fn label_box(text: &str) -> (f64, f64) {
    let em: f64 = text
        .chars()
        .map(|c| match c {
            '0'..='9' => 0.62,
            '%' => 0.86,
            _ => 0.3,
        })
        .sum();
    (em * LABEL_SIZE / 2.0 + 0.4, LABEL_SIZE * 0.72 / 2.0 + 0.3)
}

/// The four corners of a label's box centred on (x, y).
fn corners(text: &str, x: f64, y: f64) -> [(f64, f64); 4] {
    let (w, h) = label_box(text);
    [(x - w, y - h), (x + w, y - h), (x - w, y + h), (x + w, y + h)]
}

/// Where a label fits inside the slice from `start` to `end` (radians, clockwise from twelve o'clock), if anywhere:
/// every corner of its box must lie inside the slice.
fn label_spot(text: &str, start: f64, end: f64) -> Option<(f64, f64)> {
    let span = end - start;
    if span >= std::f64::consts::TAU - 1e-9 {
        return Some((16.0, 16.0));
    }
    let inside = |(x, y): (f64, f64)| {
        let (dx, dy) = (x - 16.0, 16.0 - y);
        let angle = (dx.atan2(dy) - start).rem_euclid(std::f64::consts::TAU);
        // 0.06 rad keeps the label off the white line between the slices.
        dx.hypot(dy) <= 14.0 && angle >= 0.06 && angle <= span - 0.06
    };
    let mid = start + span / 2.0;
    [9.5, 8.0, 11.0, 6.5].into_iter().find_map(|r| {
        let (x, y) = (16.0 + r * mid.sin(), 16.0 - r * mid.cos());
        corners(text, x, y).into_iter().all(inside).then_some((x, y))
    })
}

/// Just outside the pie, facing the middle of the slice: the box clear of the circle, so of the other slice too.
fn label_outside(text: &str, start: f64, end: f64) -> (f64, f64) {
    let (w, h) = label_box(text);
    let (sin, cos) = ((start + end) / 2.0).sin_cos();
    let clear = |&(x, y): &(f64, f64)| corners(text, x, y).iter().all(|(a, b)| (a - 16.0).hypot(b - 16.0) >= 15.6);
    (0..40)
        .map(|step| 15.8 + f64::from(step) * 0.25)
        .map(|r| (16.0 + (r + w) * sin, 16.0 - (r + h) * cos))
        .find(clear)
        .unwrap_or((16.0 + 26.0 * sin, 16.0 - 26.0 * cos))
}

impl DiskView {
    /// 0: enough room, 1: under the warning threshold, 2: under the critical one.
    pub fn alert_level(free_percent: u64) -> u8 {
        DiskAlert::new(free_percent).map_or(0, |a| if a.level == "critical" { 2 } else { 1 })
    }

    pub fn new(free: Option<u64>, total: Option<u64>) -> Self {
        let pie = free
            .zip(total)
            .filter(|(free, total)| *total > 0 && free <= total)
            .map(|(free, total)| Pie::new(free, total));
        let alert = pie.as_ref().and_then(|p| DiskAlert::new(p.free_percent));
        DiskView { free: Value::with_zero(free, fmt_bytes), alert, pie, size_link: None, queue: None }
    }

    /// Disk of an instance, from its last poll.
    pub fn of(inst: &Instance, s: &Status) -> Self {
        let total = match inst.kind {
            Kind::Sabnzbd => s.disk_bytes,
            Kind::Qbittorrent => inst.disk_bytes,
        };
        let view = match inst.kind {
            Kind::Sabnzbd => Self::new(s.free_bytes, total),
            Kind::Qbittorrent => Self::typed(s.free_bytes, total),
        };
        // A queue longer than what was read would be counted short, and said to fit when it may not.
        let whole = s.queue.len() >= s.queue_count as usize;
        let left = s.queue.iter().map(|q| q.left_bytes).sum();
        let fit = whole.then(|| QueueFit::new(s.free_bytes, left)).flatten();
        let queue = fit.map(|f| f.on(s.free_bytes.unwrap_or(0), left, total.unwrap_or(0)));
        DiskView { queue, ..view }
    }

    /// Disk of a qBittorrent, whose size is typed by hand.
    pub fn typed(free: Option<u64>, size: Option<u64>) -> Self {
        let view = Self::new(free, size);
        let label = || if size.is_some() { t!("Fix the disk size") } else { t!("Set the disk size") };
        DiskView { size_link: (free.is_some() && view.pie.is_none()).then(label), ..view }
    }
}

impl Pie {
    fn new(free: u64, total: u64) -> Self {
        let share = free as f64 / total as f64;
        // Rounding must announce neither "0 %" if there is room left, nor "100 %" if not everything is free.
        let free_percent = match free {
            0 => 0,
            _ if free == total => 100,
            _ => ((share * 100.0).round() as u64).clamp(1, 99),
        };
        let (sin, cos) = (share * std::f64::consts::TAU).sin_cos();
        let slice = match free {
            0 => String::new(),
            _ if free == total => "M16 1a15 15 0 0 1 0 30a15 15 0 0 1 0-30z".into(),
            _ => format!(
                "M16 16V1A15 15 0 {} 1 {:.3} {:.3}z",
                u8::from(share > 0.5),
                16.0 + 15.0 * sin,
                16.0 - 15.0 * cos
            ),
        };
        let turn = share * std::f64::consts::TAU;
        let used_percent = 100 - free_percent;
        let labels = [(free_percent, 0.0, turn, "free"), (used_percent, turn, std::f64::consts::TAU, "used")]
            .into_iter()
            .filter(|(percent, ..)| *percent > 0)
            .map(|(percent, start, end, on)| {
                let text = t!("{0}%", percent);
                let ((x, y), on) = match label_spot(&text, start, end) {
                    Some(spot) => (spot, on),
                    None => (label_outside(&text, start, end), "out"),
                };
                PieLabel { x: format!("{x:.2}"), y: format!("{y:.2}"), text, on }
            })
            .collect();
        Pie {
            used: Value::with_zero(Some(total - free), fmt_bytes),
            total: Value::new(total, fmt_bytes),
            used_percent,
            free_percent,
            slice,
            labels,
        }
    }
}

/// Figures of all instances combined, formatted. An offline instance does not count.
pub struct Totals {
    pub enabled: usize,
    pub online: usize,
    pub down: Value,
    /// Absent without qBittorrent: SABnzbd sends nothing.
    pub up: Option<Value>,
    pub queue: u32,
    /// Until every queue is done: the instances work side by side, so the longest estimate.
    pub eta: Value,
    /// When that will be, in ms: the page writes it in the time zone of the browser.
    pub end: Option<i64>,
    /// Nothing is received, sent or queued.
    pub idle: bool,
    pub left: Value,
    /// Complete torrents that are not paused. Absent without qBittorrent.
    pub seeding: Option<usize>,
    pub failures: Value,
    /// Instances they are on: id, name, how many.
    pub failed: Vec<(i64, String, u32)>,
}

impl Totals {
    pub fn new(all: &[(Instance, Snapshot)]) -> Self {
        let on: Vec<(&Instance, &Status)> = all
            .iter()
            .filter(|(i, s)| i.enabled && s.online)
            .filter_map(|(i, s)| Some((i, s.status.as_deref()?)))
            .collect();
        let live: Vec<&Status> = on.iter().map(|(_, s)| *s).collect();
        let sum = |f: fn(&Status) -> Option<u64>| live.iter().copied().filter_map(f).reduce(|a, b| a + b);
        let eta = live.iter().copied().filter_map(time_left).max();
        Totals {
            enabled: all.iter().filter(|(i, _)| i.enabled).count(),
            online: live.len(),
            down: Value::new(sum(|s| Some(s.speed_bps)), fmt_speed),
            up: sum(|s| s.up_bps).map(|b| Value::new(b, fmt_speed)),
            queue: live.iter().map(|s| s.queue_count).sum(),
            eta: Value::new(eta, fmt_duration),
            end: eta.map(|secs| crate::hub::now_ms() + secs as i64 * 1000),
            idle: !live.is_empty() && live.iter().all(|s| is_idle(s)),
            left: Value::new(sum(Status::left), fmt_bytes),
            seeding: live
                .iter()
                .filter(|s| s.up_bps.is_some())
                .map(|s| s.complete.iter().filter(|q| !q.paused).count())
                .reduce(|a, b| a + b),
            failures: Value::with_zero(sum(|s| s.failures.map(Into::into)), count),
            failed: on
                .iter()
                .filter_map(|(i, s)| Some((i.id, i.name.clone(), s.failures.filter(|n| *n > 0)?)))
                .collect(),
        }
    }
}

#[derive(Template)]
#[template(path = "dashboard.html")]
pub struct DashboardPage {
    pub nav: Nav,
    pub totals: Totals,
    pub cards: Vec<CardView>,
    /// IDs of the instances to add up in the graph, comma-separated.
    pub charted: String,
    pub add: AddView,
}

pub struct StatsData {
    pub card: CardView,
    pub flash: Option<String>,
    /// Otherwise, the figures only.
    pub can_control: bool,
}

#[derive(Template)]
#[template(path = "stats.html")]
pub struct StatsFragment {
    pub s: StatsData,
}

pub struct AddTarget {
    pub id: i64,
    pub name: String,
    pub kind: &'static str,
}

/// Adding a download by link or by file (`add_button.html` and `add_dialog.html`).
pub struct AddView {
    /// Active instances the account can control.
    pub targets: Vec<AddTarget>,
    /// What can be added, depending on these instances: (type, label).
    pub choices: Vec<(&'static str, String)>,
    /// For each type: its code, the file extensions it takes, the largest file in bytes, and the refusals shown before sending.
    pub files: Vec<FileRules>,
}

pub struct FileRules {
    pub kind: &'static str,
    pub extensions: &'static [&'static str],
    pub max: usize,
    pub wrong: String,
    pub too_big: String,
}

impl FileRules {
    fn new(kind: Kind) -> Self {
        let wrong = match kind {
            Kind::Qbittorrent => t!("A .torrent file is expected"),
            Kind::Sabnzbd => t!("A .nzb or .nzb.gz file is expected"),
        };
        FileRules {
            kind: kind.as_str(),
            extensions: files::extensions(kind),
            max: files::max_bytes(kind),
            wrong,
            too_big: files::too_big(kind).to_string(),
        }
    }
}

impl AddView {
    pub fn new<'a>(list: impl IntoIterator<Item = &'a Instance>) -> Self {
        let access = super::account::me().unwrap_or_default().access;
        let targets: Vec<_> = list
            .into_iter()
            .filter(|i| i.enabled && access.can_on(Action::Control, i.id))
            .map(|i| AddTarget { id: i.id, name: i.name.clone(), kind: i.kind.as_str() })
            .collect();
        let choices = [(Kind::Qbittorrent, t!("Add a torrent")), (Kind::Sabnzbd, t!("Add an NZB"))];
        let choices = choices
            .into_iter()
            .map(|(k, label)| (k.as_str(), label))
            .filter(|(k, _)| targets.iter().any(|t| t.kind == *k))
            .collect();
        AddView { targets, choices, files: [Kind::Qbittorrent, Kind::Sabnzbd].map(FileRules::new).into() }
    }
}

#[derive(Template)]
#[template(path = "instance.html")]
pub struct InstancePage {
    pub nav: Nav,
    pub stats: StatsData,
    pub disk: DiskView,
    pub queue: QueueList,
    /// Failure of an action on the queue.
    pub flash: Option<String>,
    pub add: AddView,
}

#[derive(Template)]
#[template(path = "history_rows.html")]
/// A page of the history of a SABnzbd instance, asked for once its page is there.
pub struct HistoryList {
    pub id: i64,
    pub q: String,
    /// Rows per page.
    pub per: u64,
    pub rows: Vec<HistoryRow>,
    pub total: u64,
    pub page: u64,
    pub pages: u64,
    pub error: Option<String>,
}

impl HistoryList {
    /// Is an actions column needed?
    pub fn any_retry(&self) -> bool {
        self.rows.iter().any(|r| r.retry)
    }

    /// Address of one of its pages.
    pub fn at(&self, page: u64) -> String {
        let query = [("q", self.q.clone()), ("per", self.per.to_string()), ("page", page.to_string())];
        let url = reqwest::Url::parse_with_params("http://oxydeck/", query).expect("valid URL");
        format!("/instances/{}/history?{}", self.id, url.query().unwrap_or_default())
    }
}

pub struct InstanceRow {
    pub id: i64,
    pub name: String,
    pub kind: &'static str,
    pub url: String,
    pub state: &'static str,
    pub state_label: String,
}

#[derive(Template)]
#[template(path = "instances.html")]
pub struct InstancesPage {
    pub nav: Nav,
    pub rows: Vec<InstanceRow>,
}

#[derive(Template)]
#[template(path = "instance_form.html")]
pub struct InstanceFormPage {
    pub nav: Nav,
    pub form: InstanceFields,
    pub error: Option<String>,
}

/// The empty form of "Add an instance", for the page that offers it.
pub fn new_instance_form() -> String {
    InstanceDialog { form: InstanceFields::default(), error: None }.render().unwrap_or_default()
}

/// The alternative limits of qBittorrent, for their dialog: as typed, empty for none.
#[derive(Template)]
#[template(path = "alt_limits_dialog.html")]
pub struct AltLimitsDialog {
    pub id: i64,
    pub name: String,
    pub down: String,
    pub up: String,
}

/// The category of a download, for its dialog.
#[derive(Template)]
#[template(path = "category_dialog.html")]
pub struct CategoryDialog {
    pub id: i64,
    pub instance: String,
    pub is_qbit: bool,
    pub item: String,
    pub name: String,
    /// Empty: none.
    pub current: String,
    pub list: Vec<String>,
}

#[derive(Template)]
#[template(path = "search.html")]
pub struct SearchPage {
    pub nav: Nav,
    /// Prowlarr or Jackett is set.
    pub set: bool,
    /// The one kind that the instances of the account take: there is then none to choose.
    pub only: Option<Kind>,
    /// The Prowlarr and Jackett to choose from, if there are several, with what they give.
    pub sources: Vec<(Vec<Kind>, Source)>,
}

impl SearchPage {
    /// The least seeds or peers that can be asked for. 0: any.
    const LEAST: [u64; 6] = [0, 1, 5, 10, 50, 100];

    fn orders(&self) -> Vec<(&'static str, String)> {
        let mut orders = vec![
            (Order::Seeds.code(), t!("Most seeds")),
            (Order::Peers.code(), t!("Most peers")),
            (Order::Size.code(), t!("Largest")),
            (Order::Date.code(), t!("Most recent")),
        ];
        // An NZB has neither seeds nor peers.
        if self.only == Some(Kind::Sabnzbd) {
            orders.drain(..2);
            orders.reverse();
        }
        orders
    }

    fn kinds(&self) -> [(&'static str, String); 3] {
        [
            ("", t!("[[kind]] All")),
            (Kind::Qbittorrent.as_str(), "Torrent".into()),
            (Kind::Sabnzbd.as_str(), "NZB".into()),
        ]
    }

    /// Code, emoji and label.
    fn topics(&self) -> impl Iterator<Item = (&'static str, &'static str, String)> {
        Topic::ALL.into_iter().map(|t| (t.code(), topic_emoji(t), topic_label(t)))
    }

    /// Name, icon and label.
    fn minimums(&self) -> [(&'static str, &'static str, String); 2] {
        [("seeds", "seedling", t!("Seeds")), ("peers", "users", t!("Peers"))]
    }
}

pub struct FoundRow {
    /// Number of the search and of the result: all that the page knows of its link.
    pub item: String,
    pub title: String,
    pub indexer: String,
    /// The Prowlarr or Jackett that gave it, if there are several.
    pub source: String,
    pub kind: &'static str,
    /// Of its first category.
    pub emoji: &'static str,
    pub topics: Vec<String>,
    pub size: String,
    pub published_ms: i64,
    /// Empty if unknown.
    pub seeds: String,
    pub peers: String,
}

fn topic_label(topic: Topic) -> String {
    match topic {
        Topic::Movies => t!("Movies"),
        Topic::Tv => t!("TV shows"),
        Topic::Anime => t!("Anime"),
        Topic::Music => t!("Music"),
        Topic::Books => t!("Books"),
        Topic::Games => t!("Games"),
        Topic::Software => t!("Software"),
        Topic::Adult => t!("Adult"),
        Topic::Other => t!("[[topic]] Other"),
    }
}

fn topic_emoji(topic: Topic) -> &'static str {
    match topic {
        Topic::Movies => "🎬",
        Topic::Tv => "📺",
        Topic::Anime => "🌸",
        Topic::Music => "🎵",
        Topic::Books => "📚",
        Topic::Games => "🎮",
        Topic::Software => "💾",
        Topic::Adult => "🔞",
        Topic::Other => "📦",
    }
}

/// Results of a search, also served alone once filtered or in another order.
#[derive(Default, Template)]
#[template(path = "found.html")]
pub struct FoundList {
    pub search: u64,
    pub query: String,
    pub rows: Vec<FoundRow>,
    /// The search found nothing, whatever the filters.
    pub nothing: bool,
    /// What went wrong beside the results.
    pub notes: Vec<String>,
    /// Something chosen since was not asked for.
    pub partial: bool,
    /// Those the filters keep, shown or not.
    pub total: u64,
    /// Results of each category and source, with the other filters as they are. Shown in the form, and empty without a
    /// search.
    pub counts: Vec<(String, String)>,
    pub error: Option<String>,
}

impl FoundList {
    /// Rows on the page: further down, a more precise search does better.
    const SHOWN: usize = 200;

    pub fn new(kept: &Search, filter: &Filter, sources: &[Source]) -> Self {
        let Search { id: search, query, scope, notes, found, .. } = kept;
        // Each keeps its number, whatever the order.
        let fit: Vec<_> = found.iter().enumerate().filter(|(_, f)| filter.fits(f)).collect();
        // None is not zero for what was not asked for.
        let count_of = |asked: bool, fits: &dyn Fn(&Found) -> bool| match asked {
            true => fit.iter().filter(|(_, f)| fits(f)).count().to_string(),
            false => String::new(),
        };
        let of_topic = |t: Topic| {
            let asked = scope.topics.is_empty() || scope.topics.contains(&t);
            (t.code().to_string(), count_of(asked, &|f| filter.from(f) && f.topics.contains(&t)))
        };
        let of_source = |s: &Source| {
            let asked = scope.sources.is_empty() || scope.sources.contains(&s.id);
            (format!("s{}", s.id), count_of(asked, &|f| filter.about(f) && f.source.id == s.id))
        };
        let counts = Topic::ALL.into_iter().map(of_topic).chain(sources.iter().map(of_source)).collect();
        let mut list: Vec<_> = fit.iter().filter(|(_, f)| filter.about(f) && filter.from(f)).collect();
        list.sort_by_key(|(_, f)| filter.order.rank(f));
        let count = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_default();
        let rows = list.iter().take(Self::SHOWN).map(|(n, f)| FoundRow {
            item: format!("{search}-{n}"),
            title: f.title.clone(),
            indexer: f.indexer.clone(),
            source: if sources.is_empty() { String::new() } else { f.source.name.clone() },
            kind: if f.kind == Kind::Qbittorrent { "Torrent" } else { "NZB" },
            emoji: topic_emoji(f.topics[0]),
            topics: f.topics.iter().filter(|t| **t != Topic::Other).map(|t| topic_label(*t)).collect(),
            size: if f.size == 0 { String::new() } else { fmt_bytes(f.size) },
            published_ms: f.published_ms,
            seeds: count(f.seeds),
            peers: count(f.peers),
        });
        FoundList {
            search: *search,
            query: query.clone(),
            rows: rows.collect(),
            nothing: found.is_empty(),
            notes: notes.clone(),
            partial: !scope.covers(filter),
            total: list.len() as u64,
            counts,
            error: None,
        }
    }

    pub fn failed(why: String, sources: &[Source]) -> Self {
        let codes = Topic::ALL.into_iter().map(|t| t.code().to_string());
        let codes = codes.chain(sources.iter().map(|s| format!("s{}", s.id)));
        let counts = codes.map(|code| (code, String::new())).collect();
        FoundList { error: Some(why), counts, ..Self::default() }
    }
}

/// Prowlarr or Jackett in its dialog, where the key never comes back. None: one to add.
#[derive(Template)]
#[template(path = "source_dialog.html")]
pub struct SourceDialog {
    pub source: Option<Source>,
}

impl SourceDialog {
    fn app(&self) -> App {
        self.source.as_ref().map(|s| s.app).unwrap_or_default()
    }
}

/// The empty form of "Add an indexer".
pub fn new_source_form() -> String {
    SourceDialog { source: None }.render().unwrap_or_default()
}

/// Where to send a result of the search.
#[derive(Template)]
#[template(path = "send_dialog.html")]
pub struct SendDialog {
    pub item: String,
    pub title: String,
    /// In bytes, 0 if unknown.
    pub size: u64,
    /// Torrents only, if the indexer says so.
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
    /// The instances that can take it: ID and name.
    pub instances: Vec<(i64, String)>,
    pub chosen: i64,
    pub categories: Vec<String>,
    /// Why there are no categories, otherwise empty.
    pub warning: String,
}

impl SendDialog {
    /// What is known of it: icon, label and value.
    fn facts(&self) -> Vec<(&'static str, String, String)> {
        let size = (self.size > 0).then(|| ("disk", t!("Size"), fmt_bytes(self.size)));
        let seeds = self.seeds.map(|n| ("seedling", t!("Seeds"), n.to_string()));
        let peers = self.peers.map(|n| ("users", t!("Peers"), n.to_string()));
        [size, seeds, peers].into_iter().flatten().collect()
    }
}

/// The warnings of SABnzbd, for their dialog.
#[derive(Template)]
#[template(path = "warnings_dialog.html")]
pub struct WarningsDialog {
    pub id: i64,
    pub name: String,
    pub list: Vec<crate::clients::Warning>,
}

/// Who a torrent is in touch with, for its dialog.
#[derive(Template)]
#[template(path = "trackers_dialog.html")]
pub struct TrackersDialog {
    pub id: i64,
    pub instance: String,
    pub item: String,
    pub contacts: crate::clients::Contacts,
}

impl crate::clients::TrackerState {
    pub fn label(self) -> String {
        match self {
            Self::Off => t!("[[tracker]] Disabled"),
            Self::Waiting => t!("Not contacted yet"),
            Self::Working => t!("[[tracker]] Working"),
            Self::Updating => t!("[[tracker]] Being contacted"),
            Self::Failing => t!("[[tracker]] Not working"),
            Self::Refused => t!("[[tracker]] Refuses"),
            Self::Unreachable => t!("[[tracker]] Unreachable"),
        }
    }

    pub fn class(self) -> &'static str {
        match self {
            Self::Working => "ok",
            Self::Failing | Self::Refused | Self::Unreachable => "bad",
            _ => "",
        }
    }
}

/// The instance form without the page around it, for its dialog.
#[derive(Template)]
#[template(path = "instance_dialog.html")]
pub struct InstanceDialog {
    pub form: InstanceFields,
    pub error: Option<String>,
}

#[derive(Template)]
#[template(path = "account.html")]
pub struct AccountPage {
    pub nav: Nav,
    pub name: String,
    pub error: Option<String>,
    pub password_error: Option<String>,
    /// "name" or "password", just saved.
    pub saved: String,
}

#[derive(Template)]
#[template(path = "test_result.html")]
pub struct TestResult {
    pub ok: bool,
    pub message: String,
    /// Shown smaller, under the message.
    pub detail: Option<String>,
}

impl TestResult {
    pub fn passed(message: String, detail: Option<String>) -> Self {
        TestResult { ok: true, message, detail }
    }

    pub fn failed(message: String) -> Self {
        TestResult { ok: false, message, detail: None }
    }
}

/// Role and instances to tick, when adding an account and in its rights (`access_fields.html`).
pub struct AccessFields {
    pub role: Role,
    /// ID, name, and whether it is assigned.
    pub instances: Vec<(i64, String, bool)>,
}

impl AccessFields {
    pub fn new(access: &Access, all: &[Instance]) -> Self {
        AccessFields {
            role: access.role,
            instances: all.iter().map(|i| (i.id, i.name.clone(), access.instances.contains(&i.id))).collect(),
        }
    }
}

pub struct UserRow {
    pub id: i64,
    /// Otherwise OpenID Connect.
    pub is_local: bool,
    pub username: String,
    /// Name given by the provider, if it differs from the identifier.
    pub name: String,
    /// SQLite UTC date, "YYYY-MM-DD HH:MM:SS".
    pub created_at: String,
    pub is_me: bool,
    pub fields: AccessFields,
    /// Group that makes this account a global admin, whatever its role here.
    pub group: Option<String>,
}

impl UserRow {
    /// URL of the actions on this account.
    pub fn path(&self) -> String {
        if self.is_local { format!("/users/{}", self.id) } else { format!("/users/sso/{}", self.id) }
    }

    /// Tells the two kinds of accounts apart, each with its own numbers.
    pub fn key(&self) -> String {
        format!("{}-{}", if self.is_local { "local" } else { "sso" }, self.id)
    }

    /// Numbers of the assigned instances, to tick the boxes.
    pub fn assigned(&self) -> String {
        self.fields
            .instances
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(id, ..)| id.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Role in effect.
    pub fn role(&self) -> Role {
        if self.group.is_some() { Role::Admin } else { self.fields.role }
    }

    /// Visible instances, spelled out.
    pub fn instances(&self) -> String {
        if self.role() == Role::Admin {
            return t!("All");
        }
        let names: Vec<_> =
            self.fields.instances.iter().filter(|(_, _, on)| *on).map(|(_, name, _)| name.as_str()).collect();
        if names.is_empty() { "—".into() } else { names.join(", ") }
    }

    pub fn created(&self) -> String {
        let iso = self.created_at.split(' ').next().unwrap_or("");
        let [y, m, d] = iso.split('-').collect::<Vec<_>>()[..] else { return iso.into() };
        match lang() {
            Lang::En => iso.into(),
            Lang::Fr | Lang::Es | Lang::It => format!("{d}/{m}/{y}"),
            Lang::De | Lang::Pl | Lang::Uk | Lang::Nb => format!("{d}.{m}.{y}"),
            Lang::Nl => format!("{d}-{m}-{y}"),
            Lang::Sv => iso.into(),
            Lang::Fi => format!("{}.{}.{y}", d.trim_start_matches('0'), m.trim_start_matches('0')),
            // No leading zero, and in a single block: "5. 12. 2026".
            Lang::Cs => format!("{}.\u{a0}{}.\u{a0}{y}", d.trim_start_matches('0'), m.trim_start_matches('0')),
        }
    }
}

#[derive(Template)]
#[template(path = "users.html")]
pub struct UsersPage {
    pub nav: Nav,
    pub rows: Vec<UserRow>,
    /// Blank: Viewer, no instance.
    pub fields: AccessFields,
}

/// Fields shared by the instance form and the wizard (`instance_fields.html`).
pub struct InstanceFields {
    pub id: Option<i64>,
    pub kind: String,
    pub name: String,
    pub url: String,
    pub username: String,
    pub enabled: bool,
    /// Disk size as typed, and its unit: tera or giga.
    pub disk: String,
    pub disk_tera: bool,
}

impl Default for InstanceFields {
    fn default() -> Self {
        InstanceFields {
            id: None,
            kind: "sabnzbd".into(),
            name: String::new(),
            url: String::new(),
            username: String::new(),
            enabled: true,
            disk: String::new(),
            disk_tera: true,
        }
    }
}

#[derive(Template)]
#[template(path = "setup_account.html")]
pub struct SetupAccountPage {
    pub look: Look,
    pub username: String,
    pub error: Option<String>,
}

#[derive(Template)]
#[template(path = "setup_instance.html")]
pub struct SetupInstancePage {
    pub look: Look,
    pub form: InstanceFields,
    pub error: Option<String>,
}

/// Fields of the OpenID Connect form. The secret is not in it: it is never shown again.
#[derive(Default)]
pub struct OidcFields {
    pub enabled: bool,
    pub issuer: String,
    pub client_id: String,
    pub allowed_group: String,
    pub admin_group: String,
    pub name: String,
    pub scopes: String,
    pub groups_claim: String,
}

/// Groups claim field of the OpenID Connect form.
#[derive(Template)]
#[template(path = "oidc_lists.html")]
pub struct OidcLists {
    /// Claims offered by the issuer; `None`: free text.
    pub claims: Option<Vec<String>>,
    /// Claim in effect, chosen in the list.
    pub claim: String,
    pub claim_text: String,
    /// The issuer was asked: if a list is missing, say so.
    pub asked: bool,
}

#[derive(Template)]
#[template(path = "settings.html")]
pub struct SettingsPage {
    pub nav: Nav,
    /// Offered frequencies, in seconds.
    pub refresh: Vec<u64>,
    /// Thresholds (warning, critical), as typed in case of error.
    pub disk: (String, String),
    pub disk_error: Option<String>,
    /// Without its headers, which may hold a token: only whether there are some.
    pub hook: Webhook,
    pub has_headers: bool,
    pub hook_error: Option<String>,
    pub sources: Vec<Source>,
    pub sources_error: Option<String>,
    /// The list of the indexers was asked for, or has something to say.
    pub open_sources: bool,
    pub form: OidcFields,
    /// Scope and claim fields, also served alone once the issuer has given its lists.
    pub lists: OidcLists,
    pub has_secret: bool,
    pub redirect_uri: String,
    pub in_env: bool,
    pub in_db: bool,
    /// Block that was just saved.
    pub saved: String,
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;

    fn torrent(name: &str, priority: Priority) -> QueueItem {
        QueueItem {
            id: String::new(),
            name: name.into(),
            paused: false,
            priority,
            category: None,
            tags: vec![],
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
    fn durations() {
        let _fr = crate::i18n::french();
        assert_eq!(fmt_duration(760), "12 min 40");
        assert_eq!(fmt_duration(3900), "1 h 05");
        assert_eq!(fmt_duration(93784), "1 j 2 h");
    }

    /// The units of a duration are those of the language, for the hours as for the days.
    #[tokio::test]
    async fn durations_use_the_units_of_the_language() {
        let shown = |lang| i18n::scope(lang, false, async { [45, 760, 3900, 93784].map(fmt_duration) });
        assert_eq!(shown(i18n::Lang::Uk).await, ["45 с", "12 хв 40", "1 год 05", "1 д 2 год"]);
        assert_eq!(shown(i18n::Lang::Nl).await, ["45 s", "12 min 40", "1 u 05", "1 d 2 u"]);
        assert_eq!(shown(i18n::Lang::En).await, ["45 s", "12 min 40", "1 h 05", "1 d 2 h"]);
    }

    #[tokio::test]
    async fn nothing_is_shown_as_a_dash() {
        let _fr = crate::i18n::french();
        let dash = r#"<span role="img" aria-label="aucune valeur">—</span>"#;
        for format in [fmt_bytes, fmt_speed, fmt_duration, count] {
            assert_eq!([Value::new(0, format), Value::new(None, format)].map(|v| v.to_string()), [dash, dash]);
            assert!(!Value::new(1, format).is_none());
        }
        assert_eq!(Value::with_zero(Some(0), fmt_bytes).to_string(), "0 o", "full disk");
        assert_eq!(Value::with_zero(None, fmt_bytes).to_string(), dash);
        i18n::scope(Lang::En, true, async { assert!(Value::NONE.to_string().contains(r#"aria-label="no value""#)) })
            .await;

        // An idle instance: neither "0 o/s" nor "0 s", but the full disk and the limit stay written.
        let idle = Status { up_bps: Some(0), eta_secs: Some(0), free_bytes: Some(0), ..Default::default() };
        let all = [fleet(Kind::Qbittorrent, true, Some(idle))];
        let c = CardView::new(&all[0].0, Some(all[0].1.clone()), None);
        assert!(c.idle && c.progress.is_none() && Totals::new(&all).idle);
        assert!([&c.speed, &c.up, &c.eta, &c.queue].into_iter().all(Value::is_none));
        assert_eq!((c.free.to_string(), c.limit.to_string()), ("0 o".into(), "aucune".into()));
        // Offline, the last figures disappear.
        let last = Status {
            speed_bps: 9,
            up_bps: Some(9),
            eta_secs: Some(9),
            free_bytes: Some(9),
            queue_count: 9,
            ..Default::default()
        };
        let gone = Snapshot { at: 1, status: Some(last.into()), ..Default::default() };
        let c = CardView::new(&all[0].0, Some(gone), None);
        assert!([&c.speed, &c.up, &c.eta, &c.free, &c.queue].into_iter().all(Value::is_none) && !c.idle);
        let t = Totals::new(&all);
        assert!([&t.down, &t.left, &t.eta].into_iter().all(Value::is_none) && t.end.is_none());
        assert_eq!((t.up, t.queue, t.seeding, t.failures.to_string()), (Some(Value::NONE), 0, Some(0), dash.into()));
    }

    /// Time left: what is still to receive at the speed of the moment, the same sum for both kinds of software.
    /// qBittorrent's own figure only counts the torrents being received, not those that wait.
    #[test]
    fn time_left_is_what_remains_at_the_current_speed() {
        let item = |left_bytes| crate::clients::QueueItem {
            id: String::new(),
            name: String::new(),
            paused: false,
            priority: crate::clients::Priority::Level(crate::clients::Level::Normal),
            category: None,
            tags: vec![],
            percent: 0,
            size_bytes: left_bytes,
            left_bytes,
            eta_secs: None,
            status: String::new(),
            source: None,
            ratio: None,
            sent_bytes: None,
            up_bps: 0,
        };
        let busy = |speed_bps, eta_secs| Status {
            speed_bps,
            eta_secs,
            queue_count: 2,
            queue: vec![item(6000), item(4000)],
            ..Default::default()
        };
        assert_eq!(time_left(&busy(10, Some(67))), Some(1000), "not the software's own figure");
        // Not moving: no end in sight, whatever the software says.
        assert_eq!(
            (time_left(&busy(0, Some(67))), time_left(&Status { paused: true, ..busy(10, None) })),
            (None, None)
        );
        assert_eq!(time_left(&Status { speed_bps: 10, ..Default::default() }), None, "nothing queued");
        // A queue longer than what was read would be counted short: the software's figure then.
        assert_eq!(time_left(&Status { queue_count: 500, ..busy(10, Some(67)) }), Some(67));
        // Rounded up: a second is not announced as none.
        assert_eq!(time_left(&Status { queue: vec![item(1)], queue_count: 1, ..busy(10, None) }), Some(1));
    }

    /// The instances work side by side: everything is done when the slowest one is.
    #[test]
    fn the_dashboard_waits_for_the_slowest_instance() {
        let _fr = crate::i18n::french();
        // Nothing read of the queue: the software's own figure stands.
        let with = |eta_secs| Some(Status { speed_bps: 1, queue_count: 1, eta_secs, ..Default::default() });
        let all = [
            fleet(Kind::Sabnzbd, true, with(Some(760))),
            fleet(Kind::Qbittorrent, true, with(Some(1200))),
            fleet(Kind::Qbittorrent, true, with(None)),
            fleet(Kind::Sabnzbd, false, with(Some(99_999))),
        ];
        assert_eq!(Totals::new(&all).eta, Value::new(1200, fmt_duration));
        assert!(Totals::new(&all[2..]).eta.is_none(), "nothing estimated, nothing said");
    }

    /// The queue shows what is received beside the size, like the progress bar, not what is left.
    #[test]
    fn a_queue_row_counts_what_is_received() {
        let item = |size_bytes, left_bytes| crate::clients::QueueItem {
            id: String::new(),
            name: String::new(),
            paused: false,
            priority: crate::clients::Priority::Level(crate::clients::Level::Normal),
            category: None,
            tags: vec![],
            percent: 0,
            size_bytes,
            left_bytes,
            eta_secs: None,
            status: String::new(),
            source: None,
            ratio: None,
            sent_bytes: None,
            up_bps: 0,
        };
        assert_eq!(QueueRow::new(&item(3000, 1000), 1).done, Value::new(2000, fmt_bytes));
        // Nothing received yet is a figure, not a missing value.
        assert_eq!(QueueRow::new(&item(3000, 3000), 1).done, Value::with_zero(Some(0), fmt_bytes));
    }

    #[test]
    fn the_place_of_a_torrent_makes_its_priority() {
        let rank = |place, count| {
            let rank = Rank::new(&torrent("a", Priority::Place(place)), count).unwrap();
            (rank.now, rank.stops.iter().map(|s| s.action).collect::<Vec<_>>())
        };
        assert_eq!(rank(1, 5), (3, vec!["bottom", "down", ""]));
        assert_eq!(rank(3, 5), (2, vec!["bottom", "", "top"]));
        assert_eq!(rank(5, 5), (1, vec!["", "up", "top"]));
        assert_eq!(rank(1, 2), (2, vec!["bottom", ""]), "nothing between two torrents");
        assert_eq!(rank(2, 2), (1, vec!["", "top"]));
        assert_eq!(rank(1, 1), (1, vec![""]), "one alone has no order");
        // The queue has grown or shrunk since it was counted.
        assert_eq!(rank(7, 5), (1, vec!["", "up", "top"]));
        assert_eq!(rank(1, 0), (1, vec![""]));
    }

    #[test]
    fn a_ratio_is_shown_even_at_zero_or_without_end() {
        let _fr = i18n::french();
        for (ratio, want) in [(Some(0.0), "0,00"), (Some(1.234), "1,23"), (Some(-1.0), "∞")] {
            let item = QueueItem { ratio, ..torrent("a", Priority::Done) };
            let row = QueueRow::new(&item, 0);
            assert!(row.ratio.to_string() == want && row.rank.is_none());
        }
        assert!(QueueRow::new(&torrent("a", Priority::Place(1)), 1).ratio.is_none());
    }

    #[test]
    fn states_are_said_in_words() {
        let _fr = i18n::french();
        for (raw, want, checking) in [
            ("checkingDL", "Vérification", true),
            ("checkingUP", "Vérification", true),
            ("checkingResumeData", "Vérification", true),
            ("stalledDL", "En attente de données", false),
            ("stoppedUP", "En pause", false),
            ("Grabbing", "Récupération du NZB", false),
            ("somethingNew", "somethingNew", false),
        ] {
            let row = QueueRow::new(&QueueItem { status: raw.into(), ..torrent("a", Priority::Done) }, 0);
            assert_eq!((row.status.as_str(), row.checking), (want, checking), "{raw}");
        }
    }

    #[test]
    fn torrents_are_filtered_and_paged() {
        let many = |name: &str, n: usize| (0..n).map(|i| torrent(&format!("{name}{i}"), Priority::Done)).collect();
        let s = Status { queue: many("q", 3), complete: many("c", 60), queue_count: 3, ..Default::default() };
        let instance = |kind| Instance {
            id: 1,
            kind,
            name: String::new(),
            base_url: String::new(),
            username: None,
            secret: String::new(),
            enabled: true,
            disk_bytes: None,
        };
        let (qbit, sab) = (instance(Kind::Qbittorrent), instance(Kind::Sabnzbd));
        let list = |inst: &Instance, s: &Status, show: &str, page: &str| {
            let l = QueueList::new(inst, s, &QueueQuery { show: show.into(), page: page.into(), ..Default::default() });
            let name = |r: Option<&QueueRow>| r.map(|r| r.name.clone()).unwrap_or_default();
            (l.show, l.rows.len(), name(l.rows.first()), name(l.rows.last()), l.page, l.pages)
        };
        let got = |show, page| list(&qbit, &s, show, page);
        assert_eq!(got("", ""), ("all", 50, "q0".into(), "c46".into(), 1, 2));
        assert_eq!(got("all", "2"), ("all", 13, "c47".into(), "c59".into(), 2, 2));
        assert_eq!(got("downloading", "9"), ("downloading", 3, "q0".into(), "q2".into(), 1, 1));
        assert_eq!(got("seeding", "9"), ("seeding", 10, "c50".into(), "c59".into(), 2, 2));
        assert_eq!(got("<b>", "0"), ("all", 50, "q0".into(), "c46".into(), 1, 2));
        let l = QueueList::new(&qbit, &s, &QueueQuery::default());
        assert_eq!(l.filters.iter().map(|f| f.count).collect::<Vec<_>>(), [63, 3, 60, 0]);
        // Paused, complete or not: a list of their own, after the others.
        let mut some = Status { queue: many("q", 2), complete: many("c", 2), ..Default::default() };
        (some.queue[0].paused, some.complete[0].paused) = (true, true);
        assert_eq!(list(&qbit, &some, "all", ""), ("all", 4, "q1".into(), "c0".into(), 1, 1));
        assert_eq!(list(&qbit, &some, "paused", ""), ("paused", 2, "q0".into(), "c0".into(), 1, 1));
        assert_eq!(list(&qbit, &some, "downloading", ""), ("downloading", 1, "q1".into(), "q1".into(), 1, 1));
        // That of SABnzbd stays in its order.
        some.complete.clear();
        assert_eq!(list(&sab, &some, "paused", ""), ("all", 2, "q0".into(), "q1".into(), 1, 1));
        // No filter for SABnzbd, nor over an empty list.
        assert!(QueueList::new(&sab, &s, &QueueQuery::default()).filters.is_empty());
        assert!(QueueList::new(&qbit, &Status::default(), &QueueQuery::default()).filters.is_empty());
    }

    #[test]
    fn a_long_tag_is_cut() {
        assert_eq!(short_tag("fifteen-letters"), "fifteen-letters");
        assert_eq!(short_tag("sixteen-letters!"), "sixteen-letter…");
        // Characters, not bytes; and no space left before the dots.
        assert_eq!(short_tag("ééééééééééééééé"), "ééééééééééééééé");
        assert_eq!(short_tag("fourteen char and more"), "fourteen char…");
    }

    #[test]
    fn the_columns_filter_the_torrents() {
        let one = |name: &str, cat: &str, tags: &[&str], state: &str| QueueItem {
            category: Some(cat.to_string()).filter(|c| !c.is_empty()),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            status: state.into(),
            ..torrent(name, Priority::Done)
        };
        let s = Status {
            queue: vec![one("Alpha", "tv", &["4k", "vo"], "error")],
            complete: vec![one("Beta", "R&D \"x\"", &[], "uploading"), one("Gamma", "", &["4k"], "stalledUP")],
            ..Default::default()
        };
        let inst = Instance {
            id: 1,
            kind: Kind::Qbittorrent,
            name: String::new(),
            base_url: String::new(),
            username: None,
            secret: String::new(),
            enabled: true,
            disk_bytes: None,
        };
        let list = |q: QueueQuery| QueueList::new(&inst, &s, &q);
        let names = |q: QueueQuery| list(q).rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>().join(" ");
        let base = QueueQuery::default;
        assert_eq!(names(base()), "Alpha Beta Gamma");
        assert_eq!(names(QueueQuery { q: " AM ".into(), ..base() }), "Gamma");
        assert_eq!(names(QueueQuery { cat: "=tv".into(), ..base() }), "Alpha");
        assert_eq!(names(QueueQuery { cat: "=".into(), ..base() }), "Gamma", "without a category");
        assert_eq!(names(QueueQuery { tag: "=4k".into(), ..base() }), "Alpha Gamma");
        assert_eq!(names(QueueQuery { tag: "=".into(), ..base() }), "Beta");
        assert_eq!(names(QueueQuery { state: "=Seeding".into(), show: "seeding".into(), ..base() }), "Beta Gamma");
        assert_eq!(names(QueueQuery { tag: "=4k".into(), cat: "=".into(), ..base() }), "Gamma", "together");
        // In a column, any of those chosen; from one column to the other, all of them.
        assert_eq!(names(QueueQuery { cat: "=tv,=".into(), ..base() }), "Alpha Gamma");
        assert_eq!(names(QueueQuery { tag: "=vo,=".into(), ..base() }), "Alpha Beta");
        assert_eq!(names(QueueQuery { cat: "=tv,=".into(), tag: "=vo".into(), ..base() }), "Alpha");
        assert_eq!(names(QueueQuery { cat: "=tv,".into(), ..base() }), "", "a comma alone is part of the name");

        // The counts follow, the choices stay, and the one in force too once no torrent has it.
        let l = list(QueueQuery { cat: "=gone".into(), ..base() });
        assert!(l.rows.is_empty() && l.chosen() == 1 && l.filters.iter().all(|f| f.count == 0));
        let cat = l.columns.iter().find(|c| c.key == "cat").unwrap();
        let choices: Vec<_> = cat.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            (choices, cat.chosen().map(|c| c.label.as_str()).collect::<Vec<_>>()),
            (vec!["gone", "R&D \"x\"", "tv", "No category"], vec!["gone"])
        );
        // Nothing to choose from: every torrent is from the same place.
        assert!(!l.columns.iter().any(|c| c.key == "from") && list(base()).chosen() == 0);
        // Seeding has its list; what is chosen can be taken back.
        let states = |q| {
            list(q)
                .columns
                .iter()
                .find(|c| c.key == "state")
                .unwrap()
                .choices
                .iter()
                .map(|c| c.toggled.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(states(base()), ["=Error"]);
        assert_eq!(states(QueueQuery { state: "=Error".into(), ..base() }), [""]);
        assert_eq!(states(QueueQuery { state: "=Seeding".into(), ..base() }), ["=Seeding,=Error", ""]);
        let both = QueueQuery { state: "=Seeding,=Error".into(), ..base() };
        assert_eq!((list(both.clone()).chosen(), states(both)), (2, vec!["=Seeding".into(), "=Error".into()]));

        // In an address, and in the page.
        assert_eq!(l.choose("cat", "=R&D \"x\""), "show=all&amp;page=1&amp;cat=%3DR%26D+%22x%22");
        assert_eq!(
            (l.at(2), l.unfiltered()),
            ("show=all&amp;page=2&amp;cat=%3Dgone".into(), "show=all&amp;page=1".into())
        );
    }

    /// Beside the disk: what the queue still has to receive, and whether the free space takes it.
    #[test]
    fn the_queue_is_weighed_against_the_free_space() {
        let fit = |free, left| QueueFit::new(free, left).map(|f| (f.left, f.percent, f.over));
        assert_eq!(fit(Some(20_000), 5_000), Some((Value::new(5_000, fmt_bytes), 25, false)));
        assert_eq!(fit(Some(19_000), 38_000), Some((Value::new(38_000, fmt_bytes), 100, true)));
        assert_eq!(fit(Some(0), 1), Some((Value::new(1, fmt_bytes), 100, true)), "full disk");
        assert_eq!(fit(Some(1000), 1000).map(|f| f.2), Some(false), "just fits");
        // Nothing to say of an empty queue, or without the free space.
        assert_eq!((fit(Some(20_000), 0), fit(None, 5_000)), (None, None));
    }

    /// With the size of the disk: how full it is now, and how full once the queue is received.
    #[test]
    fn the_queue_tells_how_full_the_disk_will_be() {
        let _fr = crate::i18n::french();
        let after = |free, left, total| QueueFit::new(Some(free), left).unwrap().on(free, left, total);
        let level = |f: &QueueFit| f.alert.as_ref().map(|a| a.level);
        let f = after(500, 250, 1000);
        assert_eq!((f.used, level(&f), f.stays.clone()), (Some((50, 75)), None, Value::new(250, fmt_bytes)));
        // What will be left crosses a threshold of the disk: the same alert as the disk would give then.
        assert_eq!(level(&after(500, 420, 1000)), Some("warning"));
        // The reason comes with what will be left, not just the name of the alert.
        assert_eq!(
            after(500, 420, 1000).alert.unwrap().label,
            format!("Espace disque faible : {} resteront libres (8\u{202f}%)", fmt_bytes(80))
        );
        assert_eq!(level(&after(500, 480, 1000)), Some("critical"));
        // Too much: full, and what is missing is told.
        let f = after(500, 800, 1000);
        assert_eq!((f.used, level(&f)), (Some((50, 100)), Some("critical")));
        assert_eq!(f.alert.unwrap().label, format!("Il manque {} : la file ne tient pas", fmt_bytes(300)));
        // Not "100 %" while something stays free, as on the pie.
        assert_eq!(after(500_000, 499_999, 1_000_000).used, Some((50, 99)));
        // No pie of the disk (size unknown or wrong), no share to give.
        assert_eq!((after(500, 250, 0).used, after(500, 250, 400).used), (None, None));
    }

    #[test]
    fn the_pie_needs_a_total_and_never_lies() {
        let _fr = crate::i18n::french();
        const GIB: u64 = 1 << 30;
        let d = DiskView::new(Some(5 * GIB), None);
        assert_eq!(
            (d.free.to_string(), d.alert, d.pie.is_none()),
            ("5,00 Go".into(), None, true),
            "without the disk size, neither pie nor alert"
        );
        assert!(
            DiskView::new(None, Some(GIB)).pie.is_none()
                && DiskView::new(Some(2), Some(1)).pie.is_none()
                && DiskView::new(Some(0), Some(0)).pie.is_none()
        );

        let d = DiskView::new(Some(250 * GIB), Some(1000 * GIB));
        let pie = d.pie.unwrap();
        assert_eq!(
            (d.alert, pie.free_percent, pie.used_percent, pie.used.to_string()),
            (None, 25, 75, "750 Go".into())
        );
        assert_eq!(pie.slice, "M16 16V1A15 15 0 0 1 31.000 16.000z", "a quarter, from twelve to three o'clock");
        // Each percentage on its slice: the free quarter to the upper right, the used rest to the lower left.
        let spots: Vec<_> = pie.labels.iter().map(|l| (l.on, l.text.as_str(), l.x.as_str(), l.y.as_str())).collect();
        assert_eq!(spots, [("free", "25\u{202f}%", "22.72", "9.28"), ("used", "75\u{202f}%", "9.28", "22.72")]);
        // A slice too thin for its label has it outside, clear of the circle; a whole disk free or full has one label.
        let labels = |free| DiskView::new(Some(free * GIB), Some(100 * GIB)).pie.unwrap().labels;
        for (free, on) in [(3, ["out", "used"]), (14, ["out", "used"]), (97, ["free", "out"]), (50, ["free", "used"])] {
            let l = labels(free);
            assert_eq!(l.iter().map(|l| l.on).collect::<Vec<_>>(), on, "{free}");
            for out in l.iter().filter(|l| l.on == "out") {
                let (x, y) = (out.x.parse().unwrap(), out.y.parse().unwrap());
                assert!(corners(&out.text, x, y).iter().all(|(a, b)| (a - 16.0).hypot(b - 16.0) >= 15.6), "{free}");
            }
        }
        for free in [0, 100] {
            assert!(matches!(&labels(free)[..], [l] if (l.x.as_str(), l.y.as_str()) == ("16.00", "16.00")), "{free}");
        }
        // (free out of 18,000 Go, announced free share, alert); default thresholds: 15 and 5 %.
        for (free, percent, level) in [
            (0, 0, "critical"),
            (1, 1, "critical"),
            (900, 5, "critical"),
            (1080, 6, "warning"),
            (2700, 15, "warning"),
            (2880, 16, ""),
            (9000, 50, ""),
            (17_999, 99, ""),
            (18_000, 100, ""),
        ] {
            let d = DiskView::new(Some(free * GIB), Some(18_000 * GIB));
            assert_eq!((d.pie.unwrap().free_percent, d.alert.map_or("", |a| a.level)), (percent, level), "{free}");
        }
    }

    #[test]
    fn two_tags_are_written_and_the_others_counted() {
        for (n, shown, more) in [(0, 0, 0), (1, 1, 0), (2, 2, 0), (5, 2, 3)] {
            let tags: Vec<String> = (0..n).map(|i| format!("t{i}")).collect();
            let l = Labels::new("x".into(), &None, &tags);
            assert_eq!((l.shown.len(), l.more, l.list()), (shown, more, tags.join(", ")));
        }
    }

    #[test]
    fn a_typed_size_is_asked_for_or_questioned() {
        let _fr = crate::i18n::french();
        let of = |free, size| {
            let d = DiskView::typed(free, size);
            (d.free.to_string(), d.pie.is_some(), d.size_link)
        };
        assert_eq!(of(Some(1 << 30), Some(4 << 30)), ("1,00 Go".into(), true, None));
        assert_eq!(of(Some(1 << 30), None), ("1,00 Go".into(), false, Some("Indiquer la taille du disque".into())));
        assert_eq!(
            of(Some(4 << 30), Some(1 << 30)),
            ("4,00 Go".into(), false, Some("Corriger la taille du disque".into())),
            "never a wrong pie"
        );
        assert_eq!(of(None, Some(1 << 30)).2, None, "without free space, nothing to correct");
    }

    fn fleet(kind: Kind, enabled: bool, status: Option<Status>) -> (Instance, Snapshot) {
        let inst = Instance {
            id: 1,
            kind,
            name: "nas".into(),
            base_url: String::new(),
            username: None,
            secret: String::new(),
            enabled,
            disk_bytes: None,
        };
        (inst, Snapshot { at: 1, online: status.is_some(), last_error: None, status: status.map(Into::into) })
    }

    #[test]
    fn totals_add_up_only_what_can_be_added() {
        let _fr = crate::i18n::french();
        const GIB: u64 = 1 << 30;
        let part = |left: u64, paused| QueueItem {
            size_bytes: 4 * GIB,
            left_bytes: left * GIB,
            paused,
            ..torrent("a", Priority::Off)
        };
        let sab = Status {
            speed_bps: 1 << 20,
            free_bytes: Some(50 * GIB),
            queue_count: 2,
            queue: vec![part(4, false), part(1, false)],
            failures: Some(2),
            ..Default::default()
        };
        let qbit = Status {
            speed_bps: 1 << 20,
            up_bps: Some(1 << 20),
            free_bytes: Some(5 * GIB),
            queue_count: 1,
            queue: vec![part(2, false)],
            complete: vec![part(0, false), part(0, true), part(0, false)],
            failures: Some(0),
            ..Default::default()
        };
        let named = |name: &str, (mut inst, snap): (Instance, Snapshot)| {
            inst.name = name.into();
            (inst, snap)
        };
        let mut all = vec![
            named("nas", fleet(Kind::Sabnzbd, true, Some(sab.clone()))),
            fleet(Kind::Sabnzbd, true, None),
            fleet(Kind::Sabnzbd, false, None),
        ];
        let t = Totals::new(&all);
        assert_eq!((t.online, t.enabled, t.up, t.seeding), (1, 2, None, None), "SABnzbd alone: nothing sent");

        all.push(named("seedbox", fleet(Kind::Qbittorrent, true, Some(qbit))));
        let t = Totals::new(&all);
        assert_eq!((t.online, t.enabled, t.queue, t.seeding, t.idle), (2, 3, 3, Some(2), false));
        assert_eq!([&t.down, &t.left, &t.failures].map(ToString::to_string), ["2,00 Mo/s", "7,00 Go", "2"]);
        assert_eq!(t.failed, [(1, "nas".into(), 2)], "only where there are some");
        // The slowest one: 5 GB at 1 MB/s.
        let secs = (t.end.unwrap() - crate::hub::now_ms()) / 1000;
        assert!((5110..=5120).contains(&secs), "{secs}");

        assert_eq!(progress(&sab), Some(37));
        // Longer than what was read: the total of the software, and no share.
        let long = Status { queue_count: 80, left_bytes: Some(9 * GIB), ..sab };
        assert_eq!((long.left(), progress(&long)), (Some(9 * GIB), None));
    }
}

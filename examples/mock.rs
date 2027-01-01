//! Two fake SABnzbd, two fake qBittorrent and a fake Prowlarr, to try Oxydeck without touching the real ones: `cargo run --example mock`.
//! They take five ports in a row, SABnzbd then qBittorrent, twice, then Prowlarr. A port as argument changes the first one.
//!
//! They only answer the calls Oxydeck makes, on 127.0.0.1. Everything is made up and kept in memory:
//! the queues advance every second and refill, except what has been deleted, and rerunning the command starts from scratch.
use axum::{
    Form, Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Multipart, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::net::TcpListener;

const PORT: u16 = 8085;
/// SABnzbd one version behind, qBittorrent up to date: the two displays of Oxydeck.
const SAB_VERSION: &str = "5.1.3";
const QBIT_VERSION: &str = "v5.3.1";
pub const SAB_KEY: &str = "demo-sab";
pub const PROWLARR_KEY: &str = "demo-prowlarr";
pub const JACKETT_KEY: &str = "demo-jackett";
pub const QBIT_USER: &str = "demo";
pub const QBIT_PASSWORD: &str = "demo-qbit";
/// Session cookie, named as in qBittorrent 5.2 and later.
pub const QBIT_SESSION: &str = "QBT_SID_8086=demo-session";

const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * MIB;
/// qBittorrent's "infinite" remaining time.
const ETA_INFINITE: u64 = 8_640_000;

/// Made-up downloads: name (`#` = number), category, size in GiB.
const CATALOG: &[(&str, &str, f64)] = &[
    ("Demo.The.Blue.Hills.#.2160p.WEB", "movies", 7.4),
    ("Demo.The.Lighthouse.S01E#.1080p", "tv", 1.6),
    ("Demo.Bright.Nights.Album.#.FLAC", "music", 0.42),
    ("Demo.Linux.Distribution.#.amd64.iso", "software", 3.1),
    (
        "Demo.A.Documentary.With.A.Really.Very.Long.Name.To.Check.That.The.Table.Cuts.It.Properly.Instead.Of.Overflowing.#.1080p",
        "documentaries",
        2.3,
    ),
    ("Demo.The.Crossing.Audiobook.#", "", 0.68),
    ("Demo.Holiday.Photos.#", "archives", 5.2),
    ("Demo.The.Lighthouse.S02E#.720p", "tv", 0.9),
];

/// Tags, handed out in turn: none, one, two, then several including a very long one.
const TAGS: &[&str] = &[
    "",
    "sonarr",
    "dubbed, 4k",
    "",
    "radarr, subbed, to-keep, long-seed",
    "lidarr",
    "demo, a-tag-with-a-really-very-long-name-to-check-that-it-is-cut, hdr",
];

fn catalog(n: usize) -> (String, &'static str, f64) {
    let (name, category, gib) = CATALOG[n % CATALOG.len()];
    (name.replace('#', &format!("{:02}", n + 1)), category, gib * GIB)
}

/// Speed that undulates around `base`. No randomness: two runs look alike.
fn wave(t: f64, base: f64) -> f64 {
    base * (1.0 + 0.22 * (t / 19.0).sin() + 0.08 * (t / 4.3).sin())
}

/// Requested category, if it exists.
fn category(wanted: &str) -> &'static str {
    CATALOG.iter().map(|c| c.1).find(|c| *c == wanted).unwrap_or("")
}

/// Name taken from a link: that of a magnet, or the last piece of the address. `None` if the link contains "refused".
fn link_name(link: &str) -> Option<String> {
    let url = reqwest::Url::parse(link).ok().filter(|_| !link.contains("refused"))?;
    let dn = url.query_pairs().find(|(k, _)| k == "dn").map(|(_, v)| v.into_owned());
    let last = url.path_segments().and_then(|mut s| s.next_back().map(str::to_string)).filter(|s| !s.is_empty());
    Some(dn.or(last).unwrap_or_else(|| "Demo.Unnamed".into()))
}

/// What a file holds is not read, apart from the name of a torrent. `None` if it is not the expected kind of file.
fn torrent_name(data: &[u8], file_name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    let info = text.split_once("4:infod").filter(|_| text.starts_with('d') && text.trim_end().ends_with('e'))?.1;
    let named = info
        .split_once("4:name")
        .and_then(|(_, rest)| rest.split_once(':'))
        .and_then(|(len, rest)| rest.get(..len.parse().ok()?));
    Some(named.map_or_else(|| file_name.trim_end_matches(".torrent").to_string(), str::to_string))
}

fn nzb_name(data: &[u8], file_name: &str) -> Option<String> {
    let readable = data.starts_with(&[0x1f, 0x8b]) || String::from_utf8_lossy(data).contains("<file");
    readable.then(|| file_name.trim_end_matches(".gz").trim_end_matches(".nzb").to_string())
}

type Fields = HashMap<String, String>;

fn field<'a>(f: &'a Fields, name: &str) -> &'a str {
    f.get(name).map_or("", String::as_str)
}

/// A form, with the name and content of its file if it has one.
struct Sent {
    fields: Fields,
    file: Option<(String, Vec<u8>)>,
}

impl<S: Send + Sync> FromRequest<S> for Sent {
    type Rejection = Response;
    async fn from_request(req: Request, state: &S) -> Result<Self, Response> {
        let multipart =
            req.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"multipart/"));
        if !multipart {
            let Form(fields) = Form::from_request(req, state).await.map_err(IntoResponse::into_response)?;
            return Ok(Sent { fields, file: None });
        }
        let mut form = Multipart::from_request(req, state).await.map_err(IntoResponse::into_response)?;
        let mut sent = Sent { fields: HashMap::new(), file: None };
        while let Some(field) = form.next_field().await.map_err(IntoResponse::into_response)? {
            let name = field.name().unwrap_or_default().to_string();
            let file_name = field.file_name().map(str::to_string);
            let data = field.bytes().await.map_err(IntoResponse::into_response)?.to_vec();
            match file_name {
                Some(file_name) => sent.file = Some((file_name, data)),
                None => drop(sent.fields.insert(name, String::from_utf8_lossy(&data).into_owned())),
            }
        }
        Ok(sent)
    }
}

fn capped(speed: f64, limit: f64) -> f64 {
    if limit > 0.0 { speed.min(limit) } else { speed }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---- SABnzbd ----

struct Job {
    id: usize,
    name: String,
    category: &'static str,
    size: f64,
    left: f64,
    secs: f64,
    /// Paused on its own: it stays in the queue without advancing.
    held: bool,
    /// 2 forced, 1 high, 0 normal, -1 low.
    priority: i8,
}

impl Job {
    fn nzo_id(&self) -> String {
        format!("SABnzbd_nzo_demo{:04}", self.id)
    }
}

struct Done {
    id: usize,
    name: String,
    category: &'static str,
    size: f64,
    completed: i64,
    secs: f64,
    /// Seconds since the download ended: post-processing takes a few of them.
    age: f64,
    failed: bool,
    why: &'static str,
    /// Failure that SABnzbd can no longer restart: one in two.
    lost: bool,
}

impl Done {
    fn nzo_id(&self) -> String {
        format!("SABnzbd_nzo_demo{:04}", self.id)
    }

    fn status(&self) -> &'static str {
        match self.age {
            a if a < 10.0 => "Verifying",
            a if a < 25.0 => "Extracting",
            _ if self.failed => "Failed",
            _ => "Completed",
        }
    }
}

pub struct Sab {
    t: f64,
    next: usize,
    /// The queue is refilled up to this many jobs; a deletion lowers it, so that an emptied queue stays empty.
    target: usize,
    jobs: Vec<Job>,
    done: Vec<Done>,
    paused: bool,
    /// Seconds until a timed pause ends.
    pause_left: Option<f64>,
    /// Bytes per second, 0 = no limit.
    limit: f64,
    free: f64,
    /// Kind and text, oldest first.
    warnings: Vec<(&'static str, &'static str)>,
}

impl Sab {
    const QUEUE: usize = 7;
    /// Disk size: the free space goes back and forth between 200 and 1240 GiB.
    const DISK: f64 = 1800.0 * GIB;

    pub fn demo() -> Self {
        let mut sab = Sab {
            t: 0.0,
            next: 0,
            target: Self::QUEUE,
            jobs: vec![],
            done: vec![],
            paused: false,
            pause_left: None,
            limit: 0.0,
            free: 1240.0 * GIB,
            warnings: vec![
                ("WARNING", "Cannot connect to server news.example [502 Too many connections]"),
                ("WARNING", "URL Fetching failed: https://indexer.example/api?t=get&id=1&apikey=PERSONALKEY"),
                (
                    "ERROR",
                    "Disk error on creating file /downloads/complete/Demo.Linux\nTraceback (most recent call last):",
                ),
            ],
        };
        // More than one page of history (50 rows).
        for n in (0..64).rev() {
            let age = 600.0 + n as f64 * 5400.0;
            let job = sab.new_job();
            sab.archive(Job { secs: job.size / (40.0 * MIB), ..job }, age);
        }
        sab.refill();
        for (job, left) in sab.jobs.iter_mut().zip([0.35, 0.8]) {
            job.left = job.size * left;
        }
        sab.jobs[3].held = true;
        sab.jobs[0].priority = 1;
        sab.jobs[6].priority = -1;
        sab
    }

    fn new_job(&mut self) -> Job {
        let (name, category, size) = catalog(self.next);
        self.next += 1;
        Job { id: self.next, name, category, size, left: size, secs: 0.0, held: false, priority: 0 }
    }

    fn refill(&mut self) {
        while self.jobs.len() < self.target {
            let job = self.new_job();
            self.insert(job);
        }
    }

    /// After the downloads of the same priority, ahead of the lower-priority ones; returns the position.
    fn insert(&mut self, job: Job) -> usize {
        let at = self.jobs.iter().position(|j| j.priority < job.priority).unwrap_or(self.jobs.len());
        self.jobs.insert(at, job);
        at
    }

    /// Only the jobs really removed are named. One whose name contains "stuck" cannot be, to try a partial failure.
    fn delete(&mut self, ids: &str, files: bool) -> Value {
        let gone: Vec<Job> = self
            .jobs
            .extract_if(.., |j| {
                (ids == "all" || ids.split(',').any(|id| id == j.nzo_id())) && !j.name.contains("stuck")
            })
            .collect();
        self.target = self.target.min(self.jobs.len());
        self.free += gone.iter().map(|j| if files { j.size - j.left } else { 0.0 }).sum::<f64>();
        json!({"status": !gone.is_empty(), "nzo_ids": gone.iter().map(Job::nzo_id).collect::<Vec<_>>()})
    }

    /// Like SABnzbd: "success" even if the identifier is unknown, and a new priority restarts a paused download.
    fn act(&mut self, name: &str, id: &str, level: &str) -> Value {
        let found = self.jobs.iter().position(|j| j.nzo_id() == id);
        match (name, found, level.parse()) {
            ("pause" | "resume", found, _) => {
                if let Some(i) = found {
                    self.jobs[i].held = name == "pause";
                }
                json!({"status": true, "nzo_ids": [id]})
            }
            ("priority", Some(i), Ok(level)) if self.jobs[i].priority == level => json!({"position": i}),
            ("priority", Some(i), Ok(level)) => {
                let job = self.jobs.remove(i);
                json!({"position": self.insert(Job { priority: level, held: false, ..job })})
            }
            ("priority", None, Ok(_)) => json!({"position": -1}),
            _ => json!({"status": false, "error": "expects one parameter"}),
        }
    }

    /// `false` if the job is unknown. The priority follows, as if each category had the default one.
    fn change_category(&mut self, id: &str, cat: &str) -> bool {
        let Some(i) = self.jobs.iter().position(|j| j.nzo_id() == id) else { return false };
        let job = self.jobs.remove(i);
        self.insert(Job { category: category(cat), priority: 0, ..job });
        true
    }

    fn archive(&mut self, job: Job, age: f64) {
        let failed = self.done.len() % 6 == 2;
        self.done.insert(
            0,
            Done {
                id: job.id,
                lost: self.done.len() % 12 == 2,
                name: job.name,
                category: job.category,
                size: job.size,
                completed: unix_now() - age as i64,
                secs: job.secs,
                age,
                failed,
                why: "Repair failed, 12 blocks short (made-up message)",
            },
        );
        self.done.truncate(400);
    }

    /// The download returns to the queue under a new identifier, and leaves the history.
    fn retry(&mut self, id: &str) -> Value {
        let Some(i) = self.done.iter().position(|d| d.nzo_id() == id && d.status() == "Failed" && !d.lost) else {
            return json!({"status": false, "error": "item does not exist"});
        };
        let old = self.done.remove(i);
        let job = Job { name: old.name, category: old.category, size: old.size, left: old.size, ..self.new_job() };
        let nzo_id = job.nzo_id();
        self.insert(job);
        json!({"status": true, "nzo_id": nzo_id})
    }

    fn add(&mut self, link: &str, cat: &str) -> Value {
        match link_name(link) {
            Some(name) => self.enqueue(name, cat),
            None => json!({"status": false, "nzo_ids": []}),
        }
    }

    /// Like the real one set to "fail" duplicates: it answers "success", but the job goes straight to the history.
    fn add_file(&mut self, file: Option<(String, Vec<u8>)>, cat: &str) -> Value {
        let Some((file_name, data)) = file else { return json!({"status": false, "error": "expects one parameter"}) };
        let Some(name) = nzb_name(&data, &file_name).filter(|_| !file_name.contains("refused")) else {
            return json!({"status": false, "nzo_ids": []});
        };
        if !self.jobs.iter().any(|j| j.name == name) {
            return self.enqueue(name, cat);
        }
        let job = Job { name, category: category(cat), ..self.new_job() };
        let nzo_id = job.nzo_id();
        self.archive(job, 60.0);
        (self.done[0].failed, self.done[0].lost, self.done[0].why) = (true, true, "Duplicate NZB");
        json!({"status": true, "nzo_ids": [nzo_id]})
    }

    fn enqueue(&mut self, name: String, cat: &str) -> Value {
        let job = Job { name, category: category(cat), ..self.new_job() };
        let nzo_id = job.nzo_id();
        self.insert(job);
        json!({"status": true, "nzo_ids": [nzo_id]})
    }

    fn speed(&self) -> f64 {
        if self.paused || self.jobs.iter().all(|j| j.held) { 0.0 } else { capped(wave(self.t, 42.0 * MIB), self.limit) }
    }

    pub fn advance(&mut self, dt: f64) {
        self.t += dt;
        self.done.iter_mut().for_each(|d| d.age += dt);
        if let Some(left) = &mut self.pause_left {
            *left -= dt;
            if *left <= 0.0 {
                (self.paused, self.pause_left) = (false, None);
            }
        }
        // Two downloads at a time, the first one faster.
        let received = self.speed() * dt;
        for (job, share) in self.jobs.iter_mut().filter(|j| !j.held).zip([0.7, 0.3]) {
            let got = (received * share).min(job.left);
            job.left -= got;
            job.secs += if got > 0.0 { dt } else { 0.0 };
            self.free -= got;
        }
        let (finished, jobs) = std::mem::take(&mut self.jobs).into_iter().partition(|j| j.left <= 0.0);
        self.jobs = jobs;
        let finished: Vec<Job> = finished;
        for job in finished {
            self.archive(job, 0.0);
        }
        self.refill();
        if self.free < 200.0 * GIB {
            self.free += 900.0 * GIB;
        }
    }

    fn warning_list(&self) -> Value {
        let line = |(i, (kind, text)): (usize, &(&str, &str))| json!({"type": kind, "text": text, "time": unix_now() - 7200 + i as i64 * 1800, "origin": "mock1"});
        json!({"warnings": self.warnings.iter().enumerate().map(line).collect::<Vec<_>>()})
    }

    /// `limit` 0: the whole queue.
    fn queue(&self, limit: usize) -> Value {
        let speed = self.speed();
        let eta = |left: f64| if speed > 0.0 { hms(left / speed) } else { "0:00:00".into() };
        let mb = |bytes: f64| format!("{:.2}", bytes / MIB);
        let mut ahead = 0.0;
        let mut active = 0;
        let mut slots: Vec<Value> = self.jobs.iter().enumerate().map(|(i, j)| {
            active += usize::from(!j.held);
            ahead += if j.held { 0.0 } else { j.left };
            let status = match () {
                _ if j.held => "Paused",
                _ if active <= 2 && !self.paused => "Downloading",
                _ => "Queued",
            };
            json!({
                "index": i, "nzo_id": j.nzo_id(), "filename": j.name,
                "priority": match j.priority { 2 => "Force", 1 => "High", -1 => "Low", _ => "Normal" }, "cat": if j.category.is_empty() { "*" } else { j.category }, "status": status,
                "percentage": format!("{:.0}", (100.0 * (1.0 - j.left / j.size)).floor()),
                "mb": mb(j.size), "mbleft": mb(j.left), "timeleft": if j.held { "0:00:00".into() } else { eta(ahead) },
            })
        }).collect();
        let count = slots.len();
        slots.truncate(if limit > 0 { limit } else { count });
        json!({"queue": {
            "version": SAB_VERSION, "paused": self.paused, "have_warnings": self.warnings.len().to_string(),
            "pause_int": self.pause_left.map_or("0".into(), |s| format!("{}:{:02}", s as u64 / 60, s as u64 % 60)),
            "kbpersec": format!("{:.2}", speed / 1024.0),
            "speedlimit": "100", "speedlimit_abs": if self.limit > 0.0 { format!("{:.0}", self.limit) } else { String::new() },
            "diskspace1": format!("{:.2}", self.free / GIB), "diskspace2": format!("{:.2}", self.free / GIB),
            "diskspacetotal1": format!("{:.2}", Self::DISK / GIB), "diskspacetotal2": format!("{:.2}", Self::DISK / GIB),
            "mbleft": mb(self.jobs.iter().map(|j| j.left).sum()), "timeleft": eta(ahead),
            "noofslots": count, "noofslots_total": count, "slots": slots,
        }})
    }

    fn history(&self, start: usize, limit: usize, search: &str, ids: &str, failed: bool) -> Value {
        let wanted = |d: &&Done| {
            d.name.to_lowercase().contains(&search.to_lowercase())
                && (!failed || d.status() == "Failed")
                && (ids.is_empty() || ids.split(',').any(|id| id == d.nzo_id()))
        };
        let found: Vec<&Done> = self.done.iter().filter(wanted).collect();
        let slots: Vec<Value> = found.iter().skip(start).take(limit).map(|d| {
            let status = d.status();
            json!({
                "nzo_id": d.nzo_id(), "name": d.name, "category": if d.category.is_empty() { "*" } else { d.category }, "bytes": d.size as u64,
                "completed": d.completed, "status": status, "download_time": d.secs as u64, "postproc_time": d.age.min(25.0) as u64,
                "fail_message": if status == "Failed" { d.why } else { "" },
                "url_info": "https://indexer.example/details/1?apikey=PERSONALKEY",
            })
        }).collect();
        json!({"history": {"noofslots": found.len(), "slots": slots}})
    }

    fn set(&mut self, name: &str, value: &str) {
        match name {
            "set_pause" => {
                let minutes = value.parse().unwrap_or(0.0);
                (self.paused, self.pause_left) = (minutes > 0.0, (minutes > 0.0).then_some(minutes * 60.0));
            }
            "speedlimit" => self.limit = parse_units(value),
            _ => {}
        }
    }
}

/// Seconds → `H:MM:SS`.
fn hms(secs: f64) -> String {
    let s = secs as u64;
    format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// `400K`, `4M` or a number of bytes, like SABnzbd.
fn parse_units(value: &str) -> f64 {
    let (number, unit) = match value.strip_suffix('K') {
        Some(n) => (n, 1024.0),
        None => value.strip_suffix('M').map_or((value, 1.0), |n| (n, MIB)),
    };
    number.parse::<f64>().unwrap_or(0.0) * unit
}

pub fn sab_app(sab: Arc<Mutex<Sab>>) -> Router {
    Router::new().route("/api", post(sab_post)).layer(DefaultBodyLimit::disable()).with_state(sab)
}

/// The real one also reads the fields of the address: refused here, as they hold the key.
async fn sab_post(State(sab): State<Arc<Mutex<Sab>>>, sent: Sent) -> Json<Value> {
    sab_call(&sab, &sent.fields, sent.file)
}

fn sab_call(sab: &Mutex<Sab>, q: &Fields, file: Option<(String, Vec<u8>)>) -> Json<Value> {
    let arg = |k: &str| q.get(k).map_or("", String::as_str);
    if arg("apikey") != SAB_KEY {
        return Json(json!({"status": false, "error": "API Key Incorrect"}));
    }
    let mut sab = sab.lock().unwrap();
    match arg("mode") {
        "queue" if arg("name").is_empty() => return Json(sab.queue(arg("limit").parse().unwrap_or(0))),
        "queue" if arg("name") == "delete" => return Json(sab.delete(arg("value"), arg("del_files") == "1")),
        "queue" => return Json(sab.act(arg("name"), arg("value"), arg("value2"))),
        "history" if arg("name") == "delete" && arg("value") == "all" => {
            sab.done.retain(|d| !matches!(d.status(), "Completed" | "Failed"));
        }
        "history" => {
            return Json(sab.history(
                arg("start").parse().unwrap_or(0),
                arg("limit").parse().unwrap_or(50),
                arg("search"),
                arg("nzo_ids"),
                arg("failed_only") == "1",
            ));
        }
        "change_cat" => return Json(json!({"status": sab.change_category(arg("value"), arg("value2"))})),
        "retry" => return Json(sab.retry(arg("value"))),
        "addfile" => return Json(sab.add_file(file, arg("cat"))),
        "addurl" => return Json(sab.add(arg("name"), arg("cat"))),
        "get_cats" => {
            return Json(
                json!({"categories": ["*", "archives", "documentaries", "movies", "software", "music", "tv"]}),
            );
        }
        "warnings" if arg("name") == "clear" => sab.warnings.clear(),
        "warnings" => return Json(sab.warning_list()),
        "pause" => (sab.paused, sab.pause_left) = (true, None),
        "resume" => (sab.paused, sab.pause_left) = (false, None),
        "config" => sab.set(arg("name"), arg("value")),
        _ => return Json(json!({"status": false, "error": "not implemented"})),
    }
    Json(json!({"status": true}))
}

// ---- qBittorrent ----

struct Torrent {
    hash: String,
    name: String,
    category: &'static str,
    tags: &'static str,
    size: f64,
    left: f64,
    uploaded: f64,
    /// State when not paused: `downloading`, `stalledDL`, `queuedDL`, `metaDL`, `error`, `checkingDL`, `uploading`,
    /// `stalledUP`.
    state: &'static str,
    stopped: bool,
    /// Being checked again: the share already read.
    check: Option<f64>,
    completed: i64,
}

impl Torrent {
    fn shown_state(&self) -> &'static str {
        match (self.stopped, self.left > 0.0) {
            (_, incomplete) if self.check.is_some() => {
                if incomplete {
                    "checkingDL"
                } else {
                    "checkingUP"
                }
            }
            (false, _) => self.state,
            (true, true) => "stoppedDL",
            (true, false) => "stoppedUP",
        }
    }

    fn is(&self, state: &str) -> bool {
        !self.stopped && self.check.is_none() && self.state == state
    }
}

pub struct Qbit {
    t: f64,
    next: usize,
    /// The incomplete ones are in queue order.
    torrents: Vec<Torrent>,
    /// Queueing enabled: two torrents at a time, in order. Otherwise, all together and without priority.
    queueing: bool,
    down_limit: f64,
    up_limit: f64,
    /// The pair of limits not in force, down then up: `down_limit` and `up_limit` are always those in force.
    other_limits: (f64, f64),
    alt_limits: bool,
    free: f64,
    received: f64,
    sent: f64,
}

impl Qbit {
    pub fn demo() -> Self {
        let mut qbit = Qbit {
            t: 0.0,
            next: 100,
            torrents: vec![],
            queueing: true,
            down_limit: 0.0,
            up_limit: 0.0,
            other_limits: (2_000_000.0, 500_000.0),
            alt_limits: false,
            free: 14.0 * GIB,
            received: 3_200.0 * GIB,
            sent: 4_750.0 * GIB,
        };
        for (state, left) in [
            ("downloading", 0.22),
            ("downloading", 0.7),
            ("stalledDL", 0.55),
            ("queuedDL", 1.0),
            ("metaDL", 1.0),
            ("error", 0.4),
            ("queuedDL", 0.9),
            ("checkingDL", 0.35),
        ] {
            qbit.add(state, left);
        }
        qbit.torrents[6].stopped = true;
        for n in 0..12 {
            qbit.add(if n % 3 == 2 { "stalledUP" } else { "uploading" }, 0.0);
            let torrent = qbit.torrents.last_mut().unwrap();
            torrent.completed = unix_now() - 3000 - n * 20_000;
            torrent.uploaded = torrent.size * (0.2 + n as f64 * 0.31);
        }
        qbit
    }

    fn add(&mut self, state: &'static str, left: f64) {
        let (name, category, size) = catalog(self.next);
        self.next += 1;
        self.torrents.push(Torrent {
            hash: format!("{:040x}", self.next),
            name,
            category,
            tags: TAGS[self.next % TAGS.len()],
            size,
            left: size * left,
            uploaded: 0.0,
            state,
            stopped: false,
            check: None,
            completed: 0,
        });
    }

    /// A refused link gives "Fails.", with the same HTTP code as a success.
    fn add_link(&mut self, link: &str, cat: &str) -> &'static str {
        link_name(link).map_or("Fails.", |name| self.add_named(name, cat))
    }

    /// Like versions 4.6 to 5.1: an unreadable file is an HTTP error, a duplicate is "Fails.".
    fn add_file(&mut self, (file_name, data): (String, Vec<u8>), cat: &str) -> Response {
        match torrent_name(&data, &file_name) {
            Some(_) if file_name.contains("refused") => "Fails.".into_response(),
            Some(name) => self.add_named(name, cat).into_response(),
            None => (StatusCode::UNSUPPORTED_MEDIA_TYPE, "Error: not a valid torrent file.").into_response(),
        }
    }

    fn add_named(&mut self, name: String, cat: &str) -> &'static str {
        if self.torrents.iter().any(|t| t.name == name) {
            return "Fails.";
        }
        self.add("queuedDL", 1.0);
        let torrent = self.torrents.last_mut().unwrap();
        (torrent.name, torrent.category, torrent.tags) = (name, category(cat), "");
        self.schedule();
        "Ok."
    }

    fn alt_pair(&self) -> (f64, f64) {
        if self.alt_limits { (self.down_limit, self.up_limit) } else { self.other_limits }
    }

    fn switch_limits(&mut self) {
        self.alt_limits = !self.alt_limits;
        let usual = (self.down_limit, self.up_limit);
        (self.down_limit, self.up_limit) = self.other_limits;
        self.other_limits = usual;
    }

    /// Like the real one: an unknown torrent gives no error. With the data, the space is freed.
    fn delete(&mut self, hashes: &str, files: bool) {
        for t in self.torrents.extract_if(.., |t| hashes.split('|').any(|h| h == t.hash)) {
            self.free += if files { t.size - t.left } else { 0.0 };
        }
        self.schedule();
    }

    /// Like the real one: paused or not, and no error for an unknown torrent.
    fn recheck(&mut self, hash: &str) {
        self.torrents.iter_mut().filter(|t| t.hash == hash).for_each(|t| t.check = Some(0.0));
        self.schedule();
    }

    fn incomplete(&self) -> Vec<usize> {
        (0..self.torrents.len()).filter(|i| self.torrents[*i].left > 0.0).collect()
    }

    fn set_stopped(&mut self, hashes: &str, stopped: bool) {
        self.torrents
            .iter_mut()
            .filter(|t| hashes == "all" || hashes.split('|').any(|h| h == t.hash))
            .for_each(|t| t.stopped = stopped);
        self.schedule();
    }

    /// `false` if queueing is disabled.
    fn reorder(&mut self, hash: &str, to: fn(usize, usize) -> usize) -> bool {
        let slots = self.incomplete();
        if let Some(from) = slots.iter().position(|i| self.torrents[*i].hash == hash).filter(|_| self.queueing) {
            let torrent = self.torrents.remove(slots[from]);
            self.torrents.insert(slots[to(from, slots.len() - 1)], torrent);
            self.schedule();
        }
        self.queueing
    }

    /// The first in the queue download, the following ones wait.
    fn schedule(&mut self) {
        let mut free = if self.queueing { 2 } else { usize::MAX };
        for t in self.torrents.iter_mut().filter(|t| {
            t.left > 0.0 && !t.stopped && t.check.is_none() && ["downloading", "queuedDL"].contains(&t.state)
        }) {
            t.state = if free > 0 { "downloading" } else { "queuedDL" };
            free = free.saturating_sub(1);
        }
    }

    fn count(&self, state: &str) -> usize {
        self.torrents.iter().filter(|t| t.is(state)).count()
    }

    fn down(&self) -> f64 {
        if self.count("downloading") == 0 { 0.0 } else { capped(wave(self.t + 40.0, 11.0 * MIB), self.down_limit) }
    }

    fn up(&self) -> f64 {
        if self.count("uploading") == 0 { 0.0 } else { capped(wave(self.t * 0.7, 3.6 * MIB), self.up_limit) }
    }

    /// Speed of each downloading torrent, and of each seeding torrent.
    fn shares(&self) -> (f64, f64) {
        (self.down() / self.count("downloading").max(1) as f64, self.up() / self.count("uploading").max(1) as f64)
    }

    pub fn advance(&mut self, dt: f64) {
        self.t += dt;
        let (down, up) = self.shares();
        let mut finished = 0;
        for t in &mut self.torrents {
            // Twenty seconds, whatever the size.
            t.check = t.check.map(|done| done + dt / 20.0).filter(|done| *done < 1.0);
            if t.is("downloading") {
                let got = (down * dt).min(t.left);
                t.left -= got;
                self.received += got;
                self.free -= got;
                if t.left <= 0.0 {
                    (t.state, t.completed) = ("uploading", unix_now());
                    finished += 1;
                }
            } else if t.is("uploading") {
                t.uploaded += up * dt;
                self.sent += up * dt;
            }
        }
        // The queue never empties, even if everything is deleted.
        for _ in self.incomplete().len()..3usize.saturating_sub(finished) {
            self.add("queuedDL", 1.0);
        }
        for _ in 0..finished {
            self.add("queuedDL", 1.0);
        }
        self.schedule();
        if self.torrents.len() > 60
            && let Some(oldest) = self.torrents.iter().position(|t| t.left <= 0.0)
        {
            self.torrents.remove(oldest);
        }
        // 12 to 20 GiB free: with an entered size of 140 GB, the disk stays below the warning threshold.
        if self.free < 12.0 * GIB {
            self.free += 8.0 * GIB;
        }
    }

    fn torrent(&self, t: &Torrent, place: usize) -> Value {
        let (down, up) = self.shares();
        let down = if t.is("downloading") { down } else { 0.0 };
        let up = if t.is("uploading") { up } else { 0.0 };
        let left = t.check.map_or(t.left, |done| t.size * (1.0 - done));
        json!({
            "hash": t.hash, "priority": place, "name": t.name, "category": t.category, "tags": t.tags, "state": t.shown_state(), "size": t.size as u64, "total_size": t.size as u64,
            "amount_left": left as u64, "downloaded": (t.size - t.left) as u64, "uploaded": t.uploaded as u64,
            "progress": 1.0 - left / t.size, "ratio": t.uploaded / t.size, "dlspeed": down as u64, "upspeed": up as u64,
            "eta": if down > 0.0 { (t.left / down) as u64 } else { ETA_INFINITE },
            "num_seeds": if down > 0.0 { 12 } else { 0 }, "num_leechs": if up > 0.0 { 4 } else { 0 },
            "completion_on": t.completed,
            // As the real one gives it: the whole address, personal key included.
            "tracker": "https://tracker.example/announce/PERSONALKEY",
        })
    }

    fn maindata(&self) -> Value {
        // Position in the queue starting at 1; 0 for a complete torrent, or without queueing.
        let queue = if self.queueing { self.incomplete() } else { vec![] };
        let place = |i: usize| queue.iter().position(|q| *q == i).map_or(0, |p| p + 1);
        let torrents: serde_json::Map<String, Value> =
            self.torrents.iter().enumerate().map(|(i, t)| (t.hash.clone(), self.torrent(t, place(i)))).collect();
        json!({"rid": 1, "full_update": true, "torrents": torrents, "server_state": {
            "connection_status": "connected", "queueing": self.queueing, "dl_info_speed": self.down() as u64, "up_info_speed": self.up() as u64,
            "use_alt_speed_limits": self.alt_limits,
            "dl_rate_limit": self.down_limit as u64, "up_rate_limit": self.up_limit as u64,
            "free_space_on_disk": self.free as u64, "alltime_dl": self.received as u64, "alltime_ul": self.sent as u64,
        }})
    }

    /// The finished ones, or those whose hash is requested.
    fn info(&self, hashes: &str) -> Value {
        let wanted =
            |t: &&Torrent| if hashes.is_empty() { t.left <= 0.0 } else { hashes.split('|').any(|h| h == t.hash) };
        self.torrents.iter().filter(wanted).map(|t| self.torrent(t, 0)).collect()
    }
}

type Qb = State<Arc<Mutex<Qbit>>>;

pub fn qbit_app(qbit: Arc<Mutex<Qbit>>) -> Router {
    fn limit(f: &Fields) -> f64 {
        f.get("limit").and_then(|v| v.parse().ok()).unwrap_or(0.0)
    }
    fn stop(qbit: &Mutex<Qbit>, f: &Fields, stopped: bool) {
        qbit.lock().unwrap().set_stopped(f.get("hashes").map_or("", String::as_str), stopped);
    }
    /// Target position, from the starting position and the last one.
    fn to(place: fn(usize, usize) -> usize) -> MethodRouter<Arc<Mutex<Qbit>>> {
        post(async move |State(q): Qb, Form(f): Form<Fields>| {
            let queueing = q.lock().unwrap().reorder(f.get("hashes").map_or("", String::as_str), place);
            if queueing { StatusCode::OK } else { StatusCode::CONFLICT }
        })
    }
    /// Like the real one, for these settings only: `json={"queueing_enabled":false}`.
    fn preferences(qbit: &Mutex<Qbit>, f: &Fields) {
        let wanted: Value = f.get("json").and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        let mut qbit = qbit.lock().unwrap();
        qbit.queueing = wanted["queueing_enabled"].as_bool().unwrap_or(qbit.queueing);
        // Whole KiB/s, as the real one keeps them.
        let kept = |name: &str, now: f64| wanted[name].as_u64().map_or(now, |v| (v / 1024 * 1024) as f64);
        let (down, up) = qbit.alt_pair();
        let pair = (kept("alt_dl_limit", down), kept("alt_up_limit", up));
        if qbit.alt_limits {
            (qbit.down_limit, qbit.up_limit) = pair
        } else {
            qbit.other_limits = pair
        }
        qbit.schedule();
    }
    Router::new()
        .route("/api/v2/app/version", get(async || QBIT_VERSION))
        .route("/api/v2/sync/maindata", get(async |State(q): Qb| Json(q.lock().unwrap().maindata())))
        .route(
            "/api/v2/torrents/info",
            get(async |State(q): Qb, Query(f): Query<Fields>| Json(q.lock().unwrap().info(field(&f, "hashes")))),
        )
        .route(
            "/api/v2/torrents/categories",
            get(async || {
                Json(
                    CATALOG
                        .iter()
                        .filter(|c| !c.1.is_empty())
                        .map(|c| (c.1.to_string(), json!({"name": c.1, "savePath": ""})))
                        .collect::<serde_json::Map<_, _>>(),
                )
            }),
        )
        .route(
            "/api/v2/torrents/add",
            post(async |State(q): Qb, sent: Sent| {
                let (f, mut q) = (sent.fields, q.lock().unwrap());
                match sent.file {
                    Some(file) => q.add_file(file, field(&f, "category")),
                    None => q.add_link(field(&f, "urls"), field(&f, "category")).into_response(),
                }
            }),
        )
        .route(
            "/api/v2/torrents/delete",
            post(async |State(q): Qb, Form(f): Form<Fields>| {
                q.lock().unwrap().delete(field(&f, "hashes"), field(&f, "deleteFiles") == "true")
            }),
        )
        .route("/api/v2/torrents/stop", post(async |State(q): Qb, Form(f): Form<Fields>| stop(&q, &f, true)))
        .route("/api/v2/torrents/start", post(async |State(q): Qb, Form(f): Form<Fields>| stop(&q, &f, false)))
        .route(
            "/api/v2/torrents/recheck",
            post(async |State(q): Qb, Form(f): Form<Fields>| q.lock().unwrap().recheck(field(&f, "hashes"))),
        )
        .route(
            "/api/v2/torrents/setCategory",
            post(async |State(q): Qb, Form(f): Form<Fields>| {
                let wanted = field(&f, "category");
                if category(wanted) != wanted {
                    return StatusCode::CONFLICT;
                }
                let mut q = q.lock().unwrap();
                q.torrents
                    .iter_mut()
                    .filter(|t| t.hash == field(&f, "hashes"))
                    .for_each(|t| t.category = category(wanted));
                StatusCode::OK
            }),
        )
        // As the real one: DHT in the same list, whole addresses, and a tracker that repeats the key it refuses.
        .route(
            "/api/v2/torrents/trackers",
            get(async || {
                Json(json!([
                    {"url": "** [DHT] **", "status": 2, "msg": "", "num_seeds": 0, "num_leeches": 7},
                    {"url": "https://tracker.example/announce/PERSONALKEY", "status": 2, "msg": "", "num_seeds": 12, "num_leeches": 3},
                    {"url": "https://private.example/PERSONALKEY/announce", "status": 5, "msg": "Unknown passkey PERSONALKEY, see https://private.example/rules?key=PERSONALKEY", "num_seeds": -1, "num_leeches": -1},
                    {"url": "udp://gone.example:6969/announce", "status": 6, "msg": "Host not found", "num_seeds": -1, "num_leeches": -1},
                    {"url": "udp://spare.example:6969/announce", "status": 1, "msg": "", "num_seeds": 0, "num_leeches": 0},
                ]))
            }),
        )
        .route("/api/v2/torrents/reannounce", post(async || StatusCode::OK))
        .route("/api/v2/torrents/topPrio", to(|_, _| 0))
        .route("/api/v2/torrents/increasePrio", to(|from, _| from.saturating_sub(1)))
        .route("/api/v2/torrents/decreasePrio", to(|from, last| (from + 1).min(last)))
        .route("/api/v2/torrents/bottomPrio", to(|_, last| last))
        .route(
            "/api/v2/app/preferences",
            get(async |State(q): Qb| {
                let (down, up) = q.lock().unwrap().alt_pair();
                Json(json!({"alt_dl_limit": down as u64, "alt_up_limit": up as u64}))
            }),
        )
        .route("/api/v2/app/setPreferences", post(async |State(q): Qb, Form(f): Form<Fields>| preferences(&q, &f)))
        .route(
            "/api/v2/transfer/speedLimitsMode",
            get(async |State(q): Qb| if q.lock().unwrap().alt_limits { "1" } else { "0" }),
        )
        .route("/api/v2/transfer/toggleSpeedLimitsMode", post(async |State(q): Qb| q.lock().unwrap().switch_limits()))
        .route(
            "/api/v2/transfer/setDownloadLimit",
            post(async |State(q): Qb, Form(f): Form<Fields>| q.lock().unwrap().down_limit = limit(&f)),
        )
        .route(
            "/api/v2/transfer/setUploadLimit",
            post(async |State(q): Qb, Form(f): Form<Fields>| q.lock().unwrap().up_limit = limit(&f)),
        )
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn(need_session))
        .route("/api/v2/auth/login", post(qbit_login))
        .with_state(qbit)
}

async fn need_session(headers: HeaderMap, req: axum::extract::Request, next: Next) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|c| c.to_str().ok()).unwrap_or("");
    if cookie.split(';').any(|c| c.trim() == QBIT_SESSION) {
        next.run(req).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

async fn qbit_login(Form(f): Form<Fields>) -> Response {
    let is = |k: &str, want: &str| f.get(k).is_some_and(|v| v == want);
    if is("username", QBIT_USER) && is("password", QBIT_PASSWORD) {
        (StatusCode::NO_CONTENT, [(header::SET_COOKIE, format!("{QBIT_SESSION}; HttpOnly; SameSite=Lax; path=/"))])
            .into_response()
    } else {
        (StatusCode::UNAUTHORIZED, "Unauthorized").into_response()
    }
}

// ---- Start-up ----

/// The time that the indexers take: long for a search with "slow" in it, to see what the page shows meanwhile.
async fn think(q: &[(String, String)], ms: u64) {
    let slow = q.iter().any(|(_, v)| v.to_lowercase().contains("slow"));
    tokio::time::sleep(Duration::from_millis(if slow { 8000 } else { ms })).await;
}

/// Like the real one: every link leads back to it, with its key. A search finds made-up names that begin with what was
/// typed, and nothing for "nothing".
/// `end`: added to the names of its indexers and results, to tell several apart.
/// Without `torrents`, it only has Usenet indexers.
pub fn prowlarr_app(end: &'static str, torrents: bool) -> Router {
    let first = if torrents { "torrent" } else { "usenet" };
    Router::new()
        .route(
            "/api/v1/indexer",
            get(move |h: HeaderMap| async move { prowlarr(&h, || json!([{"enable": true, "protocol": first}, {"enable": true, "protocol": "usenet"}, {"enable": false, "protocol": "torrent"}])) }),
        )
        .route(
            "/api/v1/search",
            get(move |h: HeaderMap, Query(q): Query<Vec<(String, String)>>| async move {
                think(&q, 700).await;
                // No indexer of this type.
                if !torrents && q.iter().any(|(k, v)| k == "indexerIds" && v == "-2") {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                let host = h.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
                prowlarr(&h, || releases(host, &q, end, torrents))
            }),
        )
        .route("/{indexer}/download", get(prowlarr_download))
}

fn prowlarr(headers: &HeaderMap, answer: impl FnOnce() -> Value) -> Response {
    if headers.get("x-api-key").is_none_or(|k| k != PROWLARR_KEY) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(answer()).into_response()
}

fn releases(host: &str, asked: &[(String, String)], last: &str, torrents: bool) -> Value {
    let all = |name: &str| asked.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
    let query = all("query").concat();
    // A category stands for those under it. -1: every Usenet indexer; -2: every torrent indexer.
    let (wanted, indexers) = (all("categories"), all("indexerIds"));
    let wanted: Vec<u32> = wanted.iter().filter_map(|c| c.parse().ok()).collect();
    let fits = |c: &u32| wanted.iter().any(|w| w == c || w % 1000 == 0 && w / 1000 == c / 1000);
    if query == "nothing" {
        return json!([]);
    }
    let start = query.split_whitespace().collect::<Vec<_>>().join(".");
    // End of the name, kind of link, size in GiB, age in hours, seeds and peers, categories.
    type Made<'a> = (&'a str, &'a str, f64, f64, Option<(u32, u32)>, &'a [u32]);
    let list: [Made; 15] = [
        ("2160p.WEB.Demo", "torrent", 14.2, 30.0, Some((412, 38)), &[2000, 2045]),
        ("1080p.WEB.Demo", "torrent", 4.1, 52.0, Some((1260, 95)), &[2000, 2040]),
        (
            "1080p.BluRay.With.A.Really.Very.Long.Name.To.Check.That.The.Table.Cuts.It.Properly.Demo",
            "magnet",
            9.7,
            2200.0,
            Some((57, 4)),
            &[2000, 2050],
        ),
        ("720p.WEB.Demo", "gone", 1.9, 9000.0, Some((0, 1)), &[2000, 2040]),
        ("2160p.WEB.Usenet.Demo", "nzb", 15.0, 31.0, None, &[2000, 2045]),
        ("1080p.WEB.Usenet.Demo", "nzb", 4.3, 700.0, None, &[2000, 2040]),
        ("S01E01.1080p.WEB.Demo", "torrent", 1.6, 80.0, Some((230, 12)), &[5000, 5040]),
        ("S01E01.720p.WEB.Usenet.Demo", "nzb", 0.9, 90.0, None, &[5000, 5040]),
        ("S01E01.Anime.1080p.Demo", "torrent", 1.3, 400.0, Some((18, 2)), &[5000, 5070]),
        ("Soundtrack.FLAC.Demo", "torrent", 0.4, 1500.0, Some((9, 0)), &[3000, 3040]),
        ("Book.EPUB.Demo", "nzb", 0.004, 2600.0, None, &[7000, 7020]),
        ("Audiobook.Demo", "torrent", 0.6, 3100.0, Some((4, 1)), &[3000, 3030]),
        ("PC.Game.Demo", "torrent", 38.0, 600.0, Some((88, 51)), &[4000, 4050, 100_401]),
        ("Software.x64.Demo", "torrent", 0.2, 5000.0, Some((2, 0)), &[4000, 4010]),
        ("Unsorted.Demo", "nzb", 0.1, 6000.0, None, &[100_999]),
    ];
    let kept = list.iter().filter(|(_, link, .., categories)| {
        (torrents || *link == "nzb")
            && (wanted.is_empty() || categories.iter().any(fits))
            && (indexers.is_empty() || indexers.contains(&if *link == "nzb" { "-1" } else { "-2" }))
    });
    let found = kept.map(|(end, link, size, age, peers, categories)| {
        let title = format!("{start}.{end}{last}");
        let mut url = reqwest::Url::parse(&format!("http://{host}/1/download")).unwrap();
        url.query_pairs_mut().append_pair("apikey", PROWLARR_KEY).append_pair("link", link).append_pair("file", &title);
        let usenet = *link == "nzb";
        json!({
            "guid": title, "title": title, "size": (size * GIB) as u64, "ageMinutes": age * 60.0,
            "indexer": format!("{}{last}", if usenet { "Demo Usenet" } else { "Demo Torrents" }),
            "protocol": if usenet { "usenet" } else { "torrent" },
            "seeders": peers.map(|p| p.0), "leechers": peers.map(|p| p.1),
            "categories": categories.iter().map(|id| json!({"id": id, "name": "", "subCategories": []})).collect::<Vec<_>>(),
            if *link == "magnet" { "magnetUrl" } else { "downloadUrl" }: url.as_str(),
        })
    });
    Value::Array(found.collect())
}

/// The file of a torrent, otherwise a redirect: a magnet link, or the site of the indexer.
async fn prowlarr_download(Query(q): Query<Fields>) -> Response {
    let file = field(&q, "file");
    let to = match field(&q, "link") {
        _ if field(&q, "apikey") != PROWLARR_KEY => return StatusCode::UNAUTHORIZED.into_response(),
        "gone" => return StatusCode::GONE.into_response(),
        "torrent" => return format!("d4:infod6:lengthi1e4:name{}:{file}ee", file.len()).into_response(),
        "magnet" => format!("magnet:?xt=urn:btih:{:040x}&dn={file}", file.len()),
        _ => format!("https://indexer.example/get/{file}.nzb?key=demo-indexer"),
    };
    (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, to)]).into_response()
}

/// `end`: see `prowlarr_app`.
pub fn jackett_app(end: &'static str) -> Router {
    async fn check(Query(q): Query<Fields>, req: Request, next: Next) -> Response {
        if field(&q, if req.uri().path().starts_with("/dl/") { "jackett_apikey" } else { "apikey" }) != JACKETT_KEY {
            // Asked for its indexers, it says so in its own way.
            let refused = "<error code=\"100\" description=\"Invalid API Key\" />";
            let torznab = req.uri().path().ends_with("/torznab/api");
            return if torznab { refused.into_response() } else { StatusCode::UNAUTHORIZED.into_response() };
        }
        next.run(req).await
    }
    let indexers =
        "<indexers><indexer id=\"one\" configured=\"true\"/><indexer id=\"two\" configured=\"true\"/></indexers>";
    Router::new()
        .route("/api/v2.0/indexers/all/results/torznab/api", get(move || async move { indexers }))
        .route(
            "/api/v2.0/indexers/all/results",
            get(move |h: HeaderMap, Query(q): Query<Vec<(String, String)>>| async move {
                think(&q, 400).await;
                let host = h.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
                Json(jackett_results(host, &q, end))
            }),
        )
        .route(
            "/dl/{indexer}/",
            get(async |Query(q): Query<Fields>| {
                let file = field(&q, "file");
                format!("d4:infod6:lengthi1e4:name{}:{file}ee", file.len())
            }),
        )
        .layer(middleware::from_fn(check))
}

/// "partial" in the search: one of its indexers fails.
fn jackett_results(host: &str, asked: &[(String, String)], last: &str) -> Value {
    let query = asked.iter().find(|(k, _)| k == "Query").map_or("", |(_, v)| v.as_str());
    let wanted: Vec<u32> =
        asked.iter().filter(|(k, _)| k == "Category[]").filter_map(|(_, v)| v.parse().ok()).collect();
    let fits = |c: u32| wanted.is_empty() || wanted.iter().any(|w| *w == c || w % 1000 == 0 && w / 1000 == c / 1000);
    let start = query.split_whitespace().collect::<Vec<_>>().join(".");
    let list = [
        ("1080p.WEB.Tracker.Demo", 2040, 4.4, 310, 22, false),
        ("S02E01.1080p.Tracker.Demo", 5040, 1.8, 76, 9, true),
        ("Comic.Tracker.Demo", 7030, 0.1, 14, 1, false),
    ];
    let kept = list.iter().filter(|r| query != "nothing" && fits(r.1));
    let results: Vec<Value> = kept
        .map(|(end, category, size, seeds, peers, magnet)| {
            let title = format!("{start}.{end}{last}");
            let mut link = reqwest::Url::parse(&format!("http://{host}/dl/one/")).unwrap();
            link.query_pairs_mut().append_pair("jackett_apikey", JACKETT_KEY).append_pair("file", &title);
            let to = format!("magnet:?xt=urn:btih:{:040x}&dn={title}", title.len());
            json!({
                "Tracker": format!("Demo Tracker{last}"), "TrackerId": "one", "Title": title, "Category": [category, 100_002],
                "Size": (size * GIB) as u64, "PublishDate": "2026-12-30T18:00:00.5569381+01:00",
                "Seeders": seeds, "Peers": peers,
                "Link": (!magnet).then_some(link.as_str()), "MagnetUri": magnet.then_some(to),
            })
        })
        .collect();
    let error = query.contains("partial").then_some("Exception (two): https://indexer.example/?passkey=demo-indexer");
    json!({"Results": results, "Indexers": [
        {"ID": "one", "Name": format!("Demo Tracker{last}"), "Status": 2, "Error": null},
        {"ID": "two", "Name": format!("Demo Second{last}"), "Status": 2, "Error": error},
    ]})
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let (mut sabs, mut qbits) = ([Sab::demo(), Sab::demo()], [Qbit::demo(), Qbit::demo()]);
    // Limits in force, to see their badges; the tests start from none.
    (qbits[0].down_limit, qbits[0].up_limit) = (40_000_000.0, 5_000_000.0);
    // The second of each has been at it for longer: other downloads, other figures.
    for _ in 0..900 {
        sabs[1].advance(1.0);
        qbits[1].advance(1.0);
    }
    let (sabs, qbits) = (sabs.map(|s| Arc::new(Mutex::new(s))), qbits.map(|q| Arc::new(Mutex::new(q))));
    let first = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let mut servers = tokio::task::JoinSet::new();
    for (port, (sab, qbit)) in (first..).step_by(2).zip(sabs.iter().cloned().zip(qbits.iter().cloned())) {
        let (sab_port, qbit_port) =
            (TcpListener::bind(("127.0.0.1", port)).await?, TcpListener::bind(("127.0.0.1", port + 1)).await?);
        println!("Fake SABnzbd     : http://{}  API key: {SAB_KEY}", sab_port.local_addr()?);
        println!(
            "Fake qBittorrent : http://{}  user name: {QBIT_USER}  password: {QBIT_PASSWORD}",
            qbit_port.local_addr()?
        );
        servers.spawn(async { axum::serve(sab_port, sab_app(sab)).await });
        servers.spawn(async { axum::serve(qbit_port, qbit_app(qbit)).await });
    }
    // 8090, 8095 and 8096 are those of the compose stack.
    for (port, end, torrents) in [(first + 4, "", true), (first + 6, ".2", false)] {
        let port = TcpListener::bind(("127.0.0.1", port)).await?;
        println!("Fake Prowlarr    : http://{}  API key: {PROWLARR_KEY}", port.local_addr()?);
        servers.spawn(async move { axum::serve(port, prowlarr_app(end, torrents)).await });
    }
    for (port, end) in [(first + 9, ""), (first + 7, ".2")] {
        let port = TcpListener::bind(("127.0.0.1", port)).await?;
        println!("Fake Jackett     : http://{}  API key: {JACKETT_KEY}", port.local_addr()?);
        servers.spawn(async move { axum::serve(port, jackett_app(end)).await });
    }
    println!("Add them in Oxydeck, Instances page, Prowlarr and Jackett in its settings. Ctrl+C to stop.");
    let clock = async {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            sabs.iter().for_each(|sab| sab.lock().unwrap().advance(1.0));
            qbits.iter().for_each(|qbit| qbit.lock().unwrap().advance(1.0));
        }
    };
    tokio::select! {
        Some(ended) = servers.join_next() => ended?,
        () = clock => Ok(()),
    }
}

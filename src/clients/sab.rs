//! Client for the SABnzbd API (`/api`). Every call is a form: an address, with the API key in it, would end up in
//! the access logs of SABnzbd and of the proxies on the way.
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value;

use crate::i18n::msg;

use super::files::Upload;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{
    HistoryItem, HistoryPage, ItemAction, Level, Limit, Priority, QUEUE_MAX, QueueItem, SLOW_TIMEOUT, Status, Warning,
    host_of, hosts_only,
};

pub struct SabClient {
    http: reqwest::Client,
    base: String,
    apikey: String,
    /// Recent failures, and when they were asked for: the history has no need to be read as often as the queue.
    failures: Mutex<Option<(Instant, Option<u32>)>>,
}

const FAILURES_EVERY: Duration = Duration::from_secs(60);
const DAY_SECS: i64 = 86_400;

/// SAB returns numbers and strings interchangeably.
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() && s != "*" => Some(s.clone()),
        _ => None,
    }
}

/// `H:MM:SS` or `D:HH:MM:SS` → seconds; `0:00:00` → `None`.
pub fn parse_timeleft(s: &str) -> Option<u64> {
    let parts: Vec<u64> = s.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [d, h, m, s] => d * 86400 + h * 3600 + m * 60 + s,
        _ => return None,
    };
    (secs > 0).then_some(secs)
}

/// `nzo_id` identifier. A comma, which would separate several, is refused, as is "all", which would target them all.
pub fn is_nzo_id(id: &str) -> bool {
    !id.eq_ignore_ascii_case("all")
        && (1..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// "Repair" goes ahead of everything, like "Force". An unknown name counts as "Normal", as in SABnzbd.
fn level_of(name: &Value) -> Level {
    match name.as_str() {
        Some("Force" | "Repair") => Level::Force,
        Some("High") => Level::High,
        Some("Low") => Level::Low,
        _ => Level::Normal,
    }
}

const MIB: f64 = 1024.0 * 1024.0;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

pub fn parse_queue(body: &Value) -> Result<Status> {
    let q = body.get("queue").ok_or_else(|| anyhow!(msg!("SABnzbd response without “queue”")))?;
    let paused = q["paused"].as_bool().unwrap_or(false);
    // Temporary and final folders, sometimes on two disks: keep the one with less free space, with its own size.
    let bytes = |key: &str| num(&q[key]).map(|gb| (gb * GB) as u64);
    let disk = [("diskspace1", "diskspacetotal1"), ("diskspace2", "diskspacetotal2")]
        .into_iter()
        .filter_map(|(free, total)| Some((bytes(free)?, bytes(total))))
        .min_by_key(|(free, _)| *free);
    let limit = match num(&q["speedlimit_abs"]) {
        Some(b) if b > 0.0 => Limit::Bps(b as u64),
        _ => match num(&q["speedlimit"]) {
            Some(p) if p > 0.0 && p < 100.0 => Limit::Percent(p as u8),
            _ => Limit::None,
        },
    };
    let queue: Vec<QueueItem> = q["slots"]
        .as_array()
        .map(|slots| {
            slots
                .iter()
                .map(|s| QueueItem {
                    id: s["nzo_id"].as_str().filter(|id| is_nzo_id(id)).unwrap_or_default().to_string(),
                    paused: s["status"] == "Paused",
                    priority: Priority::Level(level_of(&s["priority"])),
                    name: name(&s["filename"]),
                    category: text(&s["cat"]),
                    // Its "labels" field carries internal hints, not tags.
                    tags: vec![],
                    percent: num(&s["percentage"]).unwrap_or(0.0) as u8,
                    size_bytes: (num(&s["mb"]).unwrap_or(0.0) * MIB) as u64,
                    left_bytes: (num(&s["mbleft"]).unwrap_or(0.0) * MIB) as u64,
                    eta_secs: s["timeleft"].as_str().and_then(parse_timeleft),
                    status: s["status"].as_str().unwrap_or("").to_string(),
                    source: None,
                    ratio: None,
                    sent_bytes: None,
                    up_bps: 0,
                })
                .collect()
        })
        .unwrap_or_default();
    let queue_count = num(&q["noofslots_total"]).or(num(&q["noofslots"])).unwrap_or(queue.len() as f64) as u32;
    let eta = if paused || queue_count == 0 { None } else { q["timeleft"].as_str().and_then(parse_timeleft) };
    Ok(Status {
        speed_bps: (num(&q["kbpersec"]).unwrap_or(0.0) * 1024.0) as u64,
        up_bps: None,
        free_bytes: disk.map(|(free, _)| free),
        disk_bytes: disk.and_then(|(_, total)| total),
        eta_secs: eta,
        paused,
        pause_left: text(&q["pause_int"]).filter(|p| p != "0"),
        limit,
        up_limit: None,
        alt_limits: None,
        alt_pair: None,
        queue_count,
        left_bytes: num(&q["mbleft"]).map(|mb| (mb * MIB) as u64),
        failures: None,
        warnings: num(&q["have_warnings"]).map(|n| n as u32),
        queue,
        complete: vec![],
        version: q["version"].as_str().unwrap_or("").to_string(),
    })
}

#[derive(Deserialize)]
struct HistoryBody {
    history: HistoryInner,
}
#[derive(Deserialize)]
struct HistoryInner {
    #[serde(default)]
    noofslots: Value,
    #[serde(default)]
    slots: Vec<Value>,
}

pub fn parse_history(body: Value) -> Result<HistoryPage> {
    let h: HistoryBody = serde_json::from_value(body).context(msg!("SABnzbd history can't be read"))?;
    let items = h
        .history
        .slots
        .iter()
        .map(|s| HistoryItem {
            id: s["nzo_id"].as_str().filter(|id| is_nzo_id(id)).unwrap_or_default().to_string(),
            name: name(&s["name"]),
            category: text(&s["category"]),
            tags: vec![],
            size_bytes: num(&s["bytes"]).unwrap_or(0.0) as u64,
            completed_at: num(&s["completed"]).unwrap_or(0.0) as i64,
            status: s["status"].as_str().unwrap_or("").to_string(),
            duration_secs: num(&s["download_time"]).map(|v| v as u64),
            postproc_secs: num(&s["postproc_time"]).map(|v| v as u64),
            fail_message: text(&s["fail_message"]).map(|m| hosts_only(&m)),
            // The page of the release at the indexer. A file sent by Sonarr or Radarr has none.
            source: s["url_info"].as_str().and_then(host_of),
        })
        .collect();
    Ok(HistoryPage { total: num(&h.history.noofslots).unwrap_or(0.0) as u64, items })
}

/// `speedlimit` value to send: `0` (= unlimited; `100` leaves `speedlimit_abs` stale) or `<n>K`, base 1024.
/// Four decimals are enough for a whole number of MB (base 1000) to arrive exact.
pub fn limit_value(bps: Option<u64>) -> String {
    match bps {
        Some(b) if b > 0 => {
            let s = format!("{:.4}", b as f64 / 1024.0);
            format!("{}K", s.trim_end_matches('0').trim_end_matches('.'))
        }
        _ => "0".into(),
    }
}

/// While it fetches a link, and after a failure to, SABnzbd names the download after it: that address may hold the key of
/// an indexer.
fn name(v: &Value) -> String {
    hosts_only(v.as_str().unwrap_or("?"))
}

/// Its first line only: after it comes the trace of an error in SABnzbd itself.
fn warning(v: &Value) -> Warning {
    Warning {
        error: v["type"].as_str().is_some_and(|t| t != "WARNING"),
        text: hosts_only(v["text"].as_str().unwrap_or("?").lines().next().unwrap_or("?")),
        at: num(&v["time"]).unwrap_or(0.0) as i64,
    }
}

impl SabClient {
    pub fn new(http: reqwest::Client, base: &str, apikey: &str) -> Self {
        SabClient {
            http,
            base: base.trim_end_matches('/').to_string(),
            apikey: apikey.to_string(),
            failures: Mutex::default(),
        }
    }

    /// Response to an already filled-in request, whether or not it reports success.
    async fn answer(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let resp =
            req.send().await.map_err(|e| anyhow!(msg!("SABnzbd can't be reached: {0}", crate::clients::why(e))))?;
        let code = resp.status();
        if !code.is_success() {
            bail!(msg!("SABnzbd answered HTTP {0}", code));
        }
        resp.json().await.map_err(|e| anyhow!(msg!("SABnzbd response can't be read: {0}", crate::clients::why(e))))
    }

    fn auth(&self) -> [(&str, &str); 2] {
        [("output", "json"), ("apikey", self.apikey.as_str())]
    }

    fn form(&self, params: &[(&str, &str)]) -> reqwest::RequestBuilder {
        self.http.post(format!("{}/api", self.base)).form(&[&self.auth(), params].concat())
    }

    async fn call(&self, params: &[(&str, &str)]) -> Result<Value> {
        let body = self.answer(self.form(params)).await?;
        if body.get("status") == Some(&Value::Bool(false)) {
            bail!(msg!("SABnzbd: {0}", body["error"].as_str().unwrap_or("?")));
        }
        Ok(body)
    }

    pub async fn status(&self) -> Result<Status> {
        let limit = QUEUE_MAX.to_string();
        let queue = [("mode", "queue"), ("limit", limit.as_str())];
        let (queue, failures) = tokio::join!(self.call(&queue), self.failures());
        Ok(Status { failures, ..parse_queue(&queue?)? })
    }

    /// Downloads that failed in the last day, `QUEUE_MAX` at most. A bonus: without them, the reading is still good.
    async fn failures(&self) -> Option<u32> {
        if let Some((at, known)) = *self.failures.lock().unwrap()
            && at.elapsed() < FAILURES_EVERY
        {
            return known;
        }
        let limit = QUEUE_MAX.to_string();
        let failed = [("mode", "history"), ("failed_only", "1"), ("limit", limit.as_str())];
        let list = self.call(&failed).await.and_then(parse_history);
        let since = crate::hub::now_ms() / 1000 - DAY_SECS;
        let recent = |h: &&HistoryItem| h.outcome() == Some(false) && h.completed_at >= since;
        let known = list.ok().map(|h| h.items.iter().filter(recent).count() as u32);
        *self.failures.lock().unwrap() = Some((Instant::now(), known));
        known
    }

    pub async fn warnings(&self) -> Result<Vec<Warning>> {
        let body = self.call(&[("mode", "warnings")]).await?;
        let mut list: Vec<_> = body["warnings"].as_array().into_iter().flatten().map(warning).collect();
        list.reverse();
        Ok(list)
    }

    pub async fn clear_warnings(&self) -> Result<()> {
        self.call(&[("mode", "warnings"), ("name", "clear")]).await?;
        Ok(())
    }

    pub async fn history(&self, start: u64, limit: u64, search: Option<&str>) -> Result<HistoryPage> {
        let (start, limit) = (start.to_string(), limit.to_string());
        let mut p = vec![("mode", "history"), ("start", start.as_str()), ("limit", limit.as_str())];
        if let Some(s) = search.filter(|s| !s.is_empty()) {
            p.push(("search", s));
        }
        parse_history(self.call(&p).await?)
    }

    /// What has ended or failed, not what is still being checked or unpacked. The files stay. Since 4.3, SABnzbd moves these
    /// rows to its archive, which `history` does not read.
    pub async fn clear_history(&self) -> Result<()> {
        self.call(&[("mode", "history"), ("name", "delete"), ("value", "all"), ("del_files", "0")]).await?;
        // The failures counted were in it.
        *self.failures.lock().unwrap() = None;
        Ok(())
    }

    pub async fn set_limit(&self, bps: Option<u64>) -> Result<()> {
        let v = limit_value(bps);
        self.call(&[("mode", "config"), ("name", "speedlimit"), ("value", &v)]).await?;
        Ok(())
    }

    pub async fn pause(&self, minutes: Option<u32>) -> Result<()> {
        match minutes {
            Some(m) => {
                let m = m.to_string();
                self.call(&[("mode", "config"), ("name", "set_pause"), ("value", &m)]).await?
            }
            None => self.call(&[("mode", "pause")]).await?,
        };
        Ok(())
    }

    pub async fn resume(&self) -> Result<()> {
        self.call(&[("mode", "resume")]).await?;
        Ok(())
    }

    pub async fn act_on(&self, id: &str, action: ItemAction) -> Result<()> {
        if !is_nzo_id(id) {
            bail!(msg!("Invalid download identifier"));
        }
        let level = match action {
            ItemAction::Pause => {
                return self.call(&[("mode", "queue"), ("name", "pause"), ("value", id)]).await.map(drop);
            }
            ItemAction::Resume => {
                return self.call(&[("mode", "queue"), ("name", "resume"), ("value", id)]).await.map(drop);
            }
            ItemAction::Level(Level::Force) => "2",
            ItemAction::Level(Level::High) => "1",
            ItemAction::Level(Level::Normal) => "0",
            ItemAction::Level(Level::Low) => "-1",
            ItemAction::Move(_) => bail!(msg!("Unknown action")),
        };
        let answer = self.call(&[("mode", "queue"), ("name", "priority"), ("value", id), ("value2", level)]).await?;
        // SABnzbd returns the new position, or -1 if it does not know this download.
        if num(&answer["position"]).is_some_and(|p| p < 0.0) {
            bail!(msg!("This download is no longer in the queue"));
        }
        Ok(())
    }

    /// Files a download of the queue in this category, or in the default one. SABnzbd gives it the priority, the script and
    /// the processing of that category as well.
    pub async fn set_category(&self, id: &str, category: Option<&str>) -> Result<()> {
        if !is_nzo_id(id) {
            bail!(msg!("Invalid download identifier"));
        }
        let wanted = [("mode", "change_cat"), ("value", id), ("value2", category.unwrap_or("*"))];
        let body = self.answer(self.form(&wanted)).await?;
        match body["error"].as_str() {
            _ if body["status"] == true => Ok(()),
            Some(e) => bail!(msg!("SABnzbd: {0}", e)),
            None => bail!(msg!("This download is no longer in the queue")),
        }
    }

    /// Every download of the queue, including those beyond the ones shown.
    pub async fn queue_ids(&self) -> Result<Vec<String>> {
        let body = self.call(&[("mode", "queue"), ("limit", "0")]).await?;
        let slots =
            body["queue"]["slots"].as_array().ok_or_else(|| anyhow!(msg!("SABnzbd response without “queue”")))?;
        Ok(slots.iter().filter_map(|s| s["nzo_id"].as_str()).filter(|id| is_nzo_id(id)).map(str::to_string).collect())
    }

    /// Those really removed, as SABnzbd says: an unknown one is no error for it.
    async fn remove(&self, ids: &[String], with_files: bool) -> Result<Vec<String>> {
        if ids.is_empty() || !ids.iter().all(|id| is_nzo_id(id)) {
            bail!(msg!("Invalid download identifier"));
        }
        let value = ids.join(",");
        let form = [
            ("mode", "queue"),
            ("name", "delete"),
            ("value", value.as_str()),
            ("del_files", if with_files { "1" } else { "0" }),
        ];
        let body = self.answer(self.form(&form).timeout(SLOW_TIMEOUT)).await?;
        if let Some(e) = body["error"].as_str() {
            bail!(msg!("SABnzbd: {0}", e));
        }
        Ok(body["nzo_ids"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_string)).collect())
    }

    pub async fn delete(&self, id: &str, with_files: bool) -> Result<()> {
        if !self.remove(&[id.to_string()], with_files).await?.iter().any(|removed| removed == id) {
            bail!(msg!("This download is no longer in the queue"));
        }
        Ok(())
    }

    /// Removes these downloads and no others. The second number counts those still in the queue afterwards;
    /// one that finished meanwhile is in neither.
    pub async fn clear(&self, ids: &[String], with_files: bool) -> Result<(usize, usize)> {
        let removed = self.remove(ids, with_files).await?;
        let mut missing: Vec<_> = ids.iter().filter(|id| !removed.contains(id)).collect();
        if !missing.is_empty() {
            let queue = self.queue_ids().await?;
            missing.retain(|id| queue.contains(id));
        }
        Ok((ids.len().min(removed.len()), missing.len()))
    }

    /// `password`: that of the archive, here and in both ways to add one. In the body, as the key: never in an address.
    pub async fn retry(&self, id: &str, password: Option<&str>) -> Result<()> {
        if !is_nzo_id(id) {
            bail!(msg!("Invalid download identifier"));
        }
        let mut form = vec![("mode", "retry"), ("value", id)];
        form.extend(password.map(|p| ("password", p)));
        let body = self.answer(self.form(&form)).await?;
        match body["error"].as_str() {
            _ if body["status"] == true && body["nzo_id"].as_str().is_some_and(|n| !n.is_empty()) => Ok(()),
            // Row erased from the history, or incomplete files gone from the disk.
            None | Some("item does not exist") => bail!(msg!("SABnzbd can no longer restart this download")),
            Some(e) => bail!(msg!("SABnzbd: {0}", e)),
        }
    }

    /// "*", the default category, is not one to pick.
    pub async fn categories(&self) -> Result<Vec<String>> {
        let body = self.call(&[("mode", "get_cats")]).await?;
        Ok(body["categories"].as_array().map(|l| l.iter().filter_map(text).collect()).unwrap_or_default())
    }

    pub async fn add(&self, link: &str, category: Option<&str>, password: Option<&str>) -> Result<()> {
        let mut form = vec![("mode", "addurl"), ("name", link)];
        form.extend(category.map(|c| ("cat", c)));
        form.extend(password.map(|p| ("password", p)));
        let body = self.answer(self.form(&form)).await?;
        match body["error"].as_str() {
            _ if body["status"] == true => Ok(()),
            Some(e) if !e.contains(link) => bail!(msg!("SABnzbd: {0}", e)),
            _ => bail!(msg!("SABnzbd refused this link")),
        }
    }

    pub async fn add_file(&self, file: &Upload, category: Option<&str>, password: Option<&str>) -> Result<()> {
        let mut form = reqwest::multipart::Form::new().text("mode", "addfile").part("name", file.part());
        let given = [category.map(|c| ("cat", c)), password.map(|p| ("password", p))];
        for (name, value) in self.auth().into_iter().chain(given.into_iter().flatten()) {
            form = form.text(name.to_string(), value.to_string());
        }
        let body =
            self.answer(self.http.post(format!("{}/api", self.base)).timeout(SLOW_TIMEOUT).multipart(form)).await?;
        match (body["nzo_ids"][0].as_str(), body["error"].as_str()) {
            (Some(id), _) if body["status"] == true => self.check_queued(id).await,
            (_, Some(e)) => bail!(msg!("SABnzbd: {0}", e)),
            _ => bail!(msg!("SABnzbd refused this file: unreadable, or already there")),
        }
    }

    /// Depending on its settings, SABnzbd answers "success" for a duplicate, then files it in the history as failed.
    async fn check_queued(&self, id: &str) -> Result<()> {
        let queue = self.call(&[("mode", "queue"), ("nzo_ids", id)]).await?;
        let holds = |list: &Value| list.as_array().and_then(|l| l.iter().find(|s| s["nzo_id"] == id).cloned());
        if holds(&queue["queue"]["slots"]).is_some() {
            return Ok(());
        }
        let history = self.call(&[("mode", "history"), ("nzo_ids", id), ("limit", "10")]).await?;
        match holds(&history["history"]["slots"]).map(|s| text(&s["fail_message"])) {
            Some(Some(why)) => bail!(msg!("SABnzbd refused this file: {0}", why)),
            Some(None) => bail!(msg!("SABnzbd refused this file: unreadable, or already there")),
            // In neither: nothing proves a refusal.
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::http;
    use super::*;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn queue_fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/sab_queue.json")).unwrap()
    }

    #[test]
    fn a_warning_keeps_its_first_line_and_no_key() {
        let read =
            |kind: &str, text: &str| warning(&serde_json::json!({"type": kind, "text": text, "time": 1_700_000_000}));
        let w = read("ERROR", "Fetching https://indexer.example/api?t=get&apikey=KEY failed\nTraceback: KEY");
        assert_eq!(w, Warning { error: true, text: "Fetching indexer.example failed".into(), at: 1_700_000_000 });
        for (text, want) in [
            ("Disk full: /downloads", "Disk full: /downloads"),
            ("(http://u:KEY@a.example/x) and \"https://b.example/KEY\"", "(a.example) and \"b.example\""),
            ("bad https://", "bad …"),
            ("", "?"),
        ] {
            assert_eq!(read("WARNING", text).text, want);
        }
        assert!(!read("WARNING", "x").error);
    }

    #[test]
    fn a_download_named_after_its_link_shows_no_key() {
        let link = "https://indexer.example/api?t=get&id=1&apikey=KEY";
        let slot = serde_json::json!({"nzo_id": "SABnzbd_nzo_a", "filename": link, "name": link, "status": "Failed",
            "fail_message": format!("URL Fetching failed; {link}")});
        let queue = parse_queue(&serde_json::json!({"queue": {"slots": [slot]}})).unwrap().queue;
        assert_eq!(queue[0].name, "indexer.example");
        let item = parse_history(serde_json::json!({"history": {"slots": [slot]}})).unwrap().items.remove(0);
        assert_eq!(item.name, "indexer.example");
        assert_eq!(item.fail_message.as_deref(), Some("URL Fetching failed; indexer.example"));
    }

    #[test]
    fn parse_timeleft_variants() {
        assert_eq!(parse_timeleft("0:12:40"), Some(760));
        assert_eq!(parse_timeleft("1:02:03:04"), Some(93784));
        assert_eq!(parse_timeleft("0:00:00"), None);
        assert_eq!(parse_timeleft(""), None);
        assert_eq!(parse_timeleft("n/a"), None);
    }

    #[test]
    fn parse_queue_fixture() {
        let s = parse_queue(&queue_fixture()).unwrap();
        assert_eq!(s.speed_bps, (43315.2f64 * 1024.0) as u64);
        assert_eq!(s.free_bytes, Some((1843.21 * GB) as u64), "minimum of the two disks");
        assert_eq!(s.disk_bytes, Some((7300.0 * GB) as u64), "size of the same disk");
        assert_eq!(s.eta_secs, Some(760));
        assert_eq!(s.limit, Limit::Bps(10485760));
        assert_eq!((s.queue_count, s.queue.len()), (7, 2));
        assert_eq!(s.queue[0].category.as_deref(), Some("movies"));
        let rows: Vec<_> = s.queue.iter().map(|q| (q.id.as_str(), q.paused, q.priority)).collect();
        assert_eq!(
            rows,
            [
                ("SABnzbd_nzo_aaaa", false, Priority::Level(Level::High)),
                ("SABnzbd_nzo_bbbb", true, Priority::Level(Level::Normal))
            ]
        );
        assert_eq!(s.version, "5.1.3");
    }

    #[test]
    fn an_odd_identifier_offers_no_action() {
        for bad in ["", "a,b", "a b", "<b>", "a\"", &"a".repeat(65)] {
            let mut v = queue_fixture();
            v["queue"]["slots"][0]["nzo_id"] = Value::String(bad.into());
            assert_eq!(parse_queue(&v).unwrap().queue[0].id, "", "{bad}");
        }
    }

    #[tokio::test]
    async fn items_are_paused_resumed_and_prioritised_one_by_one() {
        let _fr = crate::i18n::french();
        let srv = MockServer::start().await;
        let id = "SABnzbd_nzo_aaaa";
        let expect = async |name: &str, level: Option<&str>, answer: Value| {
            let mut m = Mock::given(path("/api"))
                .and(body_string_contains("mode=queue"))
                .and(body_string_contains(format!("name={name}")))
                .and(body_string_contains(format!("value={id}")));
            if let Some(level) = level {
                m = m.and(body_string_contains(format!("value2={level}")));
            }
            m.respond_with(ResponseTemplate::new(200).set_body_json(answer)).expect(1).mount(&srv).await;
        };
        let done = || serde_json::json!({"status": true, "nzo_ids": [id]});
        expect("pause", None, done()).await;
        expect("resume", None, done()).await;
        for (level, place) in [("2", 0), ("1", 1), ("0", 4), ("-1", -1)] {
            expect("priority", Some(level), serde_json::json!({"position": place})).await;
        }
        let c = SabClient::new(http(), &srv.uri(), "k");
        for name in ["pause", "resume", "force", "high", "normal"] {
            c.act_on(id, ItemAction::parse(name).unwrap()).await.unwrap();
        }
        let gone = c.act_on(id, ItemAction::Level(Level::Low)).await.unwrap_err().to_string();
        assert_eq!(gone, "Ce téléchargement n'est plus dans la file");
        // Nothing is sent for a dubious identifier, nor for a qBittorrent action.
        for (id, action) in [("a,b", "pause"), ("", "resume"), (id, "top")] {
            assert!(c.act_on(id, ItemAction::parse(action).unwrap()).await.is_err());
        }
        assert_eq!(srv.received_requests().await.unwrap().len(), 6);
    }

    #[tokio::test]
    async fn the_password_of_an_archive_goes_in_the_body_alone() {
        let id = "SABnzbd_nzo_abc";
        let srv = MockServer::start().await;
        let queue = serde_json::json!({"queue": {"slots": [{"nzo_id": id}]}});
        let answers = [
            ("addurl", serde_json::json!({"status": true, "nzo_ids": [id]})),
            ("addfile", serde_json::json!({"status": true, "nzo_ids": [id]})),
            ("retry", serde_json::json!({"status": true, "nzo_id": id})),
            ("queue", queue),
        ];
        for (mode, answer) in answers {
            let given = Mock::given(body_string_contains(mode));
            given.respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&srv).await;
        }
        let nzb = br#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#;
        let file =
            crate::clients::files::check_file(crate::store::Kind::Sabnzbd, "a.nzb", nzb.to_vec().into()).unwrap();
        let c = SabClient::new(http(), &srv.uri(), "k");
        for password in [Some("s3cret & more"), None] {
            c.add("https://i.example/a", None, password).await.unwrap();
            c.add_file(&file, None, password).await.unwrap();
            c.retry(id, password).await.unwrap();
        }
        let sent = srv.received_requests().await.unwrap();
        let bodies: Vec<_> = sent.iter().map(|r| String::from_utf8_lossy(&r.body).into_owned()).collect();
        let held = |b: &&String| b.contains("s3cret+%26+more") || b.contains("s3cret & more");
        assert_eq!(bodies.iter().filter(held).count(), 3);
        assert_eq!(bodies.iter().filter(|b| b.contains("password")).count(), 3, "none is not an empty one");
        assert!(sent.iter().all(|r| r.url.query().is_none()));
    }

    #[test]
    fn the_disk_total_follows_the_fullest_disk() {
        let mut v = queue_fixture();
        v["queue"]["diskspace2"] = Value::String("12.5".into());
        let s = parse_queue(&v).unwrap();
        assert_eq!((s.free_bytes, s.disk_bytes), (Some((12.5 * GB) as u64), Some((3600.0 * GB) as u64)));
        v["queue"].as_object_mut().unwrap().remove("diskspacetotal2");
        let s = parse_queue(&v).unwrap();
        assert_eq!((s.free_bytes, s.disk_bytes), (Some((12.5 * GB) as u64), None), "never the size of the other disk");
    }

    #[test]
    fn paused_queue_has_no_eta() {
        let mut v = queue_fixture();
        v["queue"]["paused"] = Value::Bool(true);
        v["queue"]["speedlimit_abs"] = Value::String(String::new());
        v["queue"]["speedlimit"] = Value::String("100".into());
        let s = parse_queue(&v).unwrap();
        assert_eq!((s.eta_secs, s.limit), (None, Limit::None));
    }

    #[test]
    fn parse_history_fixture() {
        let v: Value = serde_json::from_str(include_str!("../../tests/fixtures/sab_history.json")).unwrap();
        let h = parse_history(v).unwrap();
        assert_eq!(h.total, 123);
        assert_eq!(h.items[0].duration_secs, Some(312));
        assert_eq!((h.items[0].source.as_deref(), &h.items[1].source), (Some("indexer.example"), &None));
        assert_eq!(h.items[1].status, "Failed");
        assert!(h.items[1].fail_message.is_some());
    }

    #[test]
    fn limit_values() {
        assert_eq!(limit_value(None), "0", "100 leaves speedlimit_abs stale in SAB");
        assert_eq!(limit_value(Some(10 * 1024 * 1024)), "10240K");
        assert_eq!(limit_value(Some(1_000_000)), "976.5625K");
    }

    #[tokio::test]
    async fn status_over_http() {
        let srv = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(body_string_contains("mode=queue"))
            .and(body_string_contains("apikey=k"))
            .respond_with(ResponseTemplate::new(200).set_body_json(queue_fixture()))
            .mount(&srv)
            .await;
        let s = SabClient::new(http(), &srv.uri(), "k").status().await.unwrap();
        assert_eq!((s.eta_secs, s.failures), (Some(760), None), "without the history, the reading is still good");

        let now = crate::hub::now_ms() / 1000;
        let slot = |status: &str, hours: i64| serde_json::json!({"name": "a", "status": status, "completed": now - hours * 3600});
        let slots = [slot("Failed", 1), slot("Failed", 23), slot("Failed", 25), slot("Completed", 1)];
        Mock::given(body_string_contains("mode=history"))
            .and(body_string_contains("failed_only=1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"history": {"noofslots": 4, "slots": slots}})),
            )
            .expect(1)
            .mount(&srv)
            .await;
        let c = SabClient::new(http(), &srv.uri(), "k");
        assert_eq!(c.status().await.unwrap().failures, Some(2), "those of the last day only");
        assert_eq!(c.status().await.unwrap().failures, Some(2), "kept a while: the history is asked for once");
        let asked = srv.received_requests().await.unwrap();
        assert!(asked.iter().all(|r| r.url.query().is_none()), "the key goes in no address");
    }

    #[tokio::test]
    async fn bad_api_key_is_error() {
        let srv = MockServer::start().await;
        Mock::given(path("/api"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status": false, "error": "API Key Incorrect"})),
            )
            .mount(&srv)
            .await;
        let err = SabClient::new(http(), &srv.uri(), "secretkey").status().await.unwrap_err().to_string();
        assert!(err.contains("API Key Incorrect"), "{err}");
        assert!(!err.contains("secretkey"));
    }

    #[tokio::test]
    async fn unreachable_error_hides_key() {
        let err = SabClient::new(http(), "http://127.0.0.1:1", "secretkey").status().await.unwrap_err().to_string();
        // The cause, not only "error sending request": refused, unknown name, certificate, timeout.
        assert!(err.to_lowercase().contains("refused"), "{err}");
        assert!(!err.contains("secretkey"), "{err}");
    }

    #[tokio::test]
    async fn controls_send_expected_params() {
        let srv = MockServer::start().await;
        for (name, value) in [("speedlimit", "10240K"), ("set_pause", "30")] {
            Mock::given(path("/api"))
                .and(body_string_contains("mode=config"))
                .and(body_string_contains(format!("name={name}")))
                .and(body_string_contains(format!("value={value}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": true})))
                .expect(1)
                .mount(&srv)
                .await;
        }
        Mock::given(path("/api"))
            .and(body_string_contains("mode=resume"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": true})))
            .expect(1)
            .mount(&srv)
            .await;
        let c = SabClient::new(http(), &srv.uri(), "k");
        c.set_limit(Some(10_485_760)).await.unwrap();
        c.pause(Some(30)).await.unwrap();
        c.resume().await.unwrap();
    }
}

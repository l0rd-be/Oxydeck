//! Notifications sent to an address chosen by a global admin: a download that ends, an instance that no longer answers,
//! a disk that fills up. One generic request, with a body written by the admin: ntfy, Discord, Gotify, Home Assistant…
//! Neither the address nor the headers go to the log: they often hold a token.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use reqwest::{
    Method, StatusCode, Url,
    header::{self, HeaderMap, HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{
    hub::{Hub, Snapshot, now_ms},
    i18n::{self, Lang, msg, t, tn},
    options,
    store::{Instance, Store},
    web::{
        AppState,
        views::{DiskView, fmt_duration},
    },
};

const SETTING: &str = "webhook";
/// Body offered to begin with.
pub const BODY: &str = r#"{"title": "{title}", "message": "{message}", "priority": {priority}}"#;
pub const ADDRESS: &str = "https://ntfy.example.org";
/// Example for the headers field.
pub const HEADERS: &str = "Authorization: Bearer …";
/// What the body can hold.
pub const PLACEHOLDERS: [&str; 4] = ["{title}", "{message}", "{instance}", "{priority}"];
pub const METHODS: [&str; 2] = ["POST", "PUT"];

/// How often the instances are looked at: their readings are in memory, this asks them nothing.
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// An instance is said to be offline after this long without an answer: a restart is not worth a notification.
const OFFLINE_MS: i64 = 60_000;
/// Beyond this many ends of the same kind on one instance at once, a single message counts them.
const ENDS_APART: usize = 3;
/// A disk is out of an alert once this many points above its threshold: around it, it would warn again and again.
const HOVER: u64 = 2;
const TIMEOUT: Duration = Duration::from_secs(10);
/// Waits before trying again, for an address that does not answer or is overloaded.
const RETRIES: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];
/// Messages waiting to be sent, the others are dropped, and the least time between two: Discord limits both.
const WAITING: usize = 100;
const APART: Duration = Duration::from_secs(1);

// No `Debug`: the address and the headers would end up in the logs.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Webhook {
    pub enabled: bool,
    pub url: String,
    pub method: String,
    /// One per line, "Name: value".
    pub headers: String,
    pub body: String,
    pub completed: bool,
    pub failed: bool,
    pub offline: bool,
    pub disk: bool,
    /// Language of the messages: that of the admin who saved it, as there is no page to ask.
    pub lang: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub title: String,
    pub text: String,
    pub instance: String,
    /// 3 for news, 4 for a problem, 5 for an urgent one: the scale of ntfy.
    pub priority: u8,
}

fn parse_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).ok().filter(|u| ["http", "https"].contains(&u.scheme()) && u.has_host());
    url.ok_or_else(|| anyhow!(msg!("the URL must start with http:// or https://")))
}

fn parse_headers(raw: &str) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    for (i, line) in raw.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let header = line.split_once(':').and_then(|(name, value)| {
            let name = HeaderName::from_bytes(name.trim().as_bytes()).ok()?;
            // Those are worked out from the request itself.
            let ours = [header::HOST, header::CONTENT_LENGTH, header::TRANSFER_ENCODING, header::CONNECTION];
            (!ours.contains(&name)).then_some((name, HeaderValue::from_bytes(value.trim().as_bytes()).ok()?))
        });
        // The line itself is not repeated: it may hold a token.
        let Some((name, value)) = header else { bail!(msg!("line {0} of the headers is not valid", i + 1)) };
        map.append(name, value);
    }
    Ok(map)
}

/// Puts the values in their places, in one pass: a name that contains "{title}" is not replaced in turn.
fn fill(template: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), template);
    while let Some(start) = rest.find('{') {
        let found = rest[start..].find('}').and_then(|len| Some((len, value(&rest[start + 1..start + len])?)));
        let (text, next) = match found {
            Some((len, value)) => (value, start + len + 1),
            None => ("{".to_string(), start + 1),
        };
        out.push_str(&rest[..start]);
        out.push_str(&text);
        rest = &rest[next..];
    }
    out + rest
}

impl Webhook {
    /// What the form holds before anything is saved: every event, and a body that suits most servers.
    pub fn offered() -> Webhook {
        Webhook {
            method: METHODS[0].into(),
            body: BODY.into(),
            completed: true,
            failed: true,
            offline: true,
            disk: true,
            ..Webhook::default()
        }
    }

    pub fn uses(&self, method: impl AsRef<str>) -> bool {
        self.method == method.as_ref()
    }

    /// What is saved, even turned off. If it can't be read, nothing is sent.
    pub fn saved(store: &Store) -> Result<Option<Webhook>> {
        Ok(store.setting(SETTING)?.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        store.set_setting(SETTING, &serde_json::to_string(self)?)
    }

    fn active(store: &Store) -> Option<Webhook> {
        match Self::saved(store) {
            Ok(hook) => hook.filter(|h| h.enabled),
            Err(e) => {
                tracing::error!("webhook settings unreadable: {e:#}");
                None
            }
        }
    }

    /// Checks what was typed. Headers left blank are the saved ones, but only for the same server:
    /// otherwise typing another address would be enough to get their token sent there.
    pub fn checked(mut self, known: Option<&Webhook>, forget_headers: bool) -> Result<Webhook> {
        let url = parse_url(&self.url)?;
        self.url = self.url.trim().to_string();
        if self.headers.trim().is_empty() && !forget_headers {
            let kept = known.filter(|k| !k.headers.is_empty());
            if kept.is_some_and(|k| parse_url(&k.url).ok().is_none_or(|u| u.origin() != url.origin())) {
                bail!(msg!("the address has changed: enter the headers again"));
            }
            self.headers = kept.map(|k| k.headers.clone()).unwrap_or_default();
        }
        parse_headers(&self.headers)?;
        if !METHODS.contains(&self.method.as_str()) {
            bail!(msg!("Unknown action"));
        }
        if self.body.trim().is_empty() {
            self.body = BODY.into();
        }
        Ok(self)
    }

    /// The body holds JSON once its places are filled: the values are then written as JSON writes them.
    fn is_json(&self) -> bool {
        let sample = fill(&self.body, |key| PLACEHOLDERS.contains(&format!("{{{key}}}").as_str()).then(|| "0".into()));
        serde_json::from_str::<serde_json::Value>(&sample).is_ok_and(|v| v.is_object() || v.is_array())
    }

    fn body_for(&self, m: &Message) -> String {
        let json = self.is_json();
        let written = |text: &str| {
            let quoted = serde_json::Value::from(text).to_string();
            if json { quoted[1..quoted.len() - 1].to_string() } else { text.to_string() }
        };
        fill(&self.body, |key| {
            Some(match key {
                "title" => written(&m.title),
                "message" => written(&m.text),
                "instance" => written(&m.instance),
                "priority" => m.priority.to_string(),
                _ => return None,
            })
        })
    }

    async fn post(&self, http: &reqwest::Client, m: &Message) -> Result<StatusCode> {
        let method = Method::from_bytes(self.method.as_bytes())?;
        let mut headers = parse_headers(&self.headers)?;
        let kind = if self.is_json() { "application/json" } else { "text/plain; charset=utf-8" };
        headers.entry(header::CONTENT_TYPE).or_insert(HeaderValue::from_static(kind));
        headers.entry(header::USER_AGENT).or_insert(HeaderValue::from_static("oxydeck"));
        let request = http.request(method, parse_url(&self.url)?).headers(headers).body(self.body_for(m));
        Ok(request
            .send()
            .await
            .map_err(|e| anyhow!(msg!("the address can't be reached: {0}", crate::clients::why(e))))?
            .status())
    }

    /// Sends one message right away, once: for the "Send a test" button. Gives the code of the answer.
    pub async fn test(&self) -> Result<u16> {
        let m = Message {
            title: t!("Test of the notifications"),
            text: t!("Notifications will arrive here"),
            instance: crate::APP_NAME.into(),
            priority: 3,
        };
        let code = self.post(&http(), &m).await?;
        if !code.is_success() {
            bail!(msg!("the address answered HTTP {0}", code.as_u16()));
        }
        Ok(code.as_u16())
    }

    /// Tries again when the address does not answer, is overloaded or fails; a refusal would be the same every time.
    async fn deliver(&self, http: &reqwest::Client, m: &Message, retries: &[Duration]) {
        for wait in retries.iter().map(Some).chain([None]) {
            let (why, again) = match self.post(http, m).await {
                Ok(code) if code.is_success() => return,
                Ok(code) => {
                    (format!("HTTP {}", code.as_u16()), code.is_server_error() || code == StatusCode::TOO_MANY_REQUESTS)
                }
                Err(e) => (format!("{e:#}"), true),
            };
            let Some(wait) = wait.filter(|_| again) else {
                tracing::warn!("webhook: a notification was not delivered: {why}");
                return;
            };
            tokio::time::sleep(*wait).await;
        }
    }
}

/// No redirect followed: the headers would go to another address.
fn http() -> reqwest::Client {
    let http = reqwest::Client::builder().timeout(TIMEOUT).redirect(reqwest::redirect::Policy::none());
    http.build().expect("HTTP client")
}

/// What was last said of an instance.
#[derive(Default)]
struct Told {
    /// Since when it has not answered.
    down_since: Option<i64>,
    offline: bool,
    /// 0: enough room, 1: under the warning threshold, 2: under the critical one.
    disk: u8,
}

#[derive(Default)]
struct Watcher {
    told: HashMap<i64, Told>,
    /// Last end of a download already looked at.
    last_end: Option<u64>,
}

impl Watcher {
    /// What has happened since the last look, in the language and with the thresholds of the current scope.
    fn look(&mut self, hook: &Webhook, hub: &Hub, now: i64) -> Vec<Message> {
        let instances: Vec<(Instance, Snapshot)> = hub.instances().into_iter().filter(|(i, _)| i.enabled).collect();
        self.told.retain(|id, _| instances.iter().any(|(i, _)| i.id == *id));
        let mut out = vec![];
        for (inst, snap) in instances.iter().filter(|(_, s)| s.at > 0) {
            let told = self.told.entry(inst.id).or_default();
            let mut say = |on: bool, title: String, text: String, priority: u8| {
                if on {
                    out.push(Message { title, text, instance: inst.name.clone(), priority });
                }
            };
            if !snap.online {
                let since = *told.down_since.get_or_insert(now);
                if !told.offline && now - since >= OFFLINE_MS {
                    told.offline = true;
                    say(hook.offline, t!("{0} is offline", inst.name), t!("No answer for a minute"), 4);
                }
                continue;
            }
            let since = told.down_since.take();
            if std::mem::take(&mut told.offline) {
                let secs = since.map_or(0, |s| (now - s) / 1000) as u64;
                say(hook.offline, t!("{0} is back online", inst.name), t!("Offline for {0}", fmt_duration(secs)), 3);
            }
            let Some(disk) = snap.status.as_ref().map(|s| DiskView::of(inst, s)) else { continue };
            let Some(free) = disk.pie.as_ref().map(|p| p.free_percent) else { continue };
            let level = DiskView::alert_level(free);
            if level > told.disk {
                let title = format!("{} ({})", disk.alert.map(|a| a.label).unwrap_or_default(), inst.name);
                say(hook.disk, title, t!("{0}% free", free), 3 + level);
                told.disk = level;
            } else if level < told.disk && DiskView::alert_level(free.saturating_sub(HOVER)) < told.disk {
                told.disk = level;
            }
        }
        out.extend(self.ends(hook, hub, &instances));
        out
    }

    fn ends(&mut self, hook: &Webhook, hub: &Hub, instances: &[(Instance, Snapshot)]) -> Vec<Message> {
        if !hook.completed && !hook.failed {
            self.last_end = None;
            return vec![];
        }
        hub.watch_ends();
        let (last, ends) = hub.ends_after(self.last_end);
        self.last_end = Some(last);
        let mut out = vec![];
        for (inst, _) in instances {
            for (ok, wanted) in [(true, hook.completed), (false, hook.failed)] {
                let names: Vec<String> = ends
                    .iter()
                    .filter(|e| wanted && e.instance == inst.id && e.ok == ok)
                    .map(|e| e.name.clone())
                    .collect();
                let texts = if names.len() > ENDS_APART {
                    vec![tn!(names.len() as u32, "{0} download|{0} downloads", names.len())]
                } else {
                    names
                };
                let title = || if ok { t!("Finished on {0}", inst.name) } else { t!("Failed on {0}", inst.name) };
                let priority = if ok { 3 } else { 4 };
                out.extend(texts.into_iter().map(|text| Message {
                    title: title(),
                    text,
                    instance: inst.name.clone(),
                    priority,
                }));
            }
        }
        out
    }
}

/// Watches the instances and sends what the admin asked for, for as long as Oxydeck runs.
pub async fn watch(st: AppState) {
    let (tx, mut rx) = mpsc::channel::<Message>(WAITING);
    let store = st.store.clone();
    // Apart, so that an address that does not answer stops neither the watch nor what comes after it.
    tokio::spawn(async move {
        let http = http();
        while let Some(m) = rx.recv().await {
            // Read at the last moment: turned off meanwhile, nothing leaves any more.
            if let Some(hook) = Webhook::active(&store) {
                hook.deliver(&http, &m, &RETRIES).await;
                tokio::time::sleep(APART).await;
            }
        }
    });
    let mut watcher = Watcher::default();
    let mut full: Option<Instant> = None;
    let mut tick = tokio::time::interval(LOOK_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let Some(hook) = Webhook::active(&st.store) else {
            watcher = Watcher::default();
            continue;
        };
        let lang = Lang::parse(&hook.lang).unwrap_or(Lang::En);
        let options = options::saved(&st.store, st.cfg.poll);
        let look = async { watcher.look(&hook, &st.hub, now_ms()) };
        for m in i18n::scope(lang, true, options::scope(options, look)).await {
            if tx.try_send(m).is_err() && full.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
                tracing::warn!("webhook: too many notifications are waiting, new ones are dropped");
                full = Some(Instant::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clients::Status, store::Kind};
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    fn all_events(url: &str) -> Webhook {
        Webhook {
            enabled: true,
            url: url.into(),
            method: "POST".into(),
            body: BODY.into(),
            completed: true,
            failed: true,
            offline: true,
            disk: true,
            ..Webhook::default()
        }
    }

    fn message(text: &str) -> Message {
        Message { title: "T".into(), text: text.into(), instance: "nas".into(), priority: 4 }
    }

    #[test]
    fn the_body_is_filled_as_json_or_as_text() {
        let hook = |body: &str| Webhook { body: body.into(), ..all_events("https://x") };
        let name = "a \"b\"\\ {title}\n";
        let json: serde_json::Value = serde_json::from_str(&hook(BODY).body_for(&message(name))).unwrap();
        assert_eq!(json, serde_json::json!({"title": "T", "message": name, "priority": 4}));
        assert_eq!(hook("{title}: {message} {other} {").body_for(&message(name)), format!("T: {name} {{other}} {{"));
        for (body, json) in
            [(BODY, true), ("[{\"a\": \"{message}\"}]", true), ("{title}", false), ("{priority}", false)]
        {
            assert_eq!(hook(body).is_json(), json, "{body}");
        }
    }

    #[test]
    fn saved_headers_are_never_sent_to_another_server() {
        let known = Webhook { headers: "X-Key: s3cret".into(), ..all_events("https://a.example/x") };
        let typed = |url: &str, headers: &str| Webhook { headers: headers.into(), ..all_events(url) };
        let check = |url: &str, headers: &str, forget| typed(url, headers).checked(Some(&known), forget);
        assert_eq!(check(" https://a.example/y ", " ", false).ok().unwrap().headers, "X-Key: s3cret");
        assert_eq!(check("https://a.example/y", "", true).ok().unwrap().headers, "");
        assert_eq!(check("https://b.example/x", "", true).ok().unwrap().headers, "");
        for url in ["https://b.example/x", "http://a.example/x", "https://a.example:8443/x"] {
            assert!(check(url, "", false).is_err(), "{url}");
        }
        for headers in ["s3cret", "X Key: a", "X: a\u{1}", "Host: b", "ok: 1\n\nbad"] {
            let e = check("https://a.example/x", headers, false).err().unwrap().to_string();
            assert!(!e.contains("s3cret"), "{e}");
        }
        for url in ["", "ftp://a", "file:///etc/passwd", "http://", "a.example"] {
            assert!(check(url, "", true).is_err(), "{url}");
        }
    }

    fn hub_with(enabled: bool) -> Hub {
        let hub = Hub::new(Duration::from_secs(3600));
        hub.upsert(Instance {
            id: 1,
            kind: Kind::Sabnzbd,
            name: "nas".into(),
            base_url: "not an address".into(),
            username: None,
            secret: "k".into(),
            enabled,
            disk_bytes: None,
        });
        hub
    }

    fn free(percent: u64) -> Result<Status> {
        Ok(Status { free_bytes: Some(percent), disk_bytes: Some(100), ..Status::default() })
    }

    fn titles(messages: Vec<Message>) -> Vec<String> {
        messages.into_iter().map(|m| format!("{} / {} / {}", m.title, m.text, m.priority)).collect()
    }

    #[tokio::test]
    async fn an_outage_is_told_after_a_minute_then_its_end() {
        let (hub, hook, mut w) = (hub_with(true), all_events("https://x"), Watcher::default());
        let down = || hub.record(1, Err(anyhow!("down")));
        hub.record(1, free(50));
        assert!(w.look(&hook, &hub, 0).is_empty());
        // Too short to be told, neither its start nor its end.
        down();
        assert!(w.look(&hook, &hub, 1_000).is_empty());
        hub.record(1, free(50));
        assert!(w.look(&hook, &hub, 50_000).is_empty());
        down();
        assert!(w.look(&hook, &hub, 100_000).is_empty());
        assert_eq!(titles(w.look(&hook, &hub, 160_000)), ["nas is offline / No answer for a minute / 4"]);
        assert!(w.look(&hook, &hub, 900_000).is_empty(), "only once");
        hub.record(1, free(50));
        assert_eq!(titles(w.look(&hook, &hub, 400_000)), ["nas is back online / Offline for 5 min 00 / 3"]);

        // An event that was not asked for, or an instance turned off: nothing.
        let quiet = Webhook { offline: false, ..hook.clone() };
        down();
        assert!(w.look(&quiet, &hub, 500_000).is_empty() && w.look(&quiet, &hub, 600_000).is_empty());
        let off = hub_with(false);
        off.record(1, Err(anyhow!("down")));
        assert!(w.look(&hook, &off, 0).is_empty() && w.look(&hook, &off, 100_000).is_empty());
    }

    #[tokio::test]
    async fn a_disk_warns_once_per_threshold() {
        let (hub, hook, mut w) = (hub_with(true), all_events("https://x"), Watcher::default());
        let mut at = |percent| {
            hub.record(1, free(percent));
            titles(w.look(&hook, &hub, 0))
        };
        assert!(at(16).is_empty());
        assert_eq!(at(15), ["Low disk space (nas) / 15% free / 4"]);
        // Around the threshold: nothing more, until it is well clear of it.
        assert!(at(16).is_empty() && at(15).is_empty() && at(14).is_empty());
        assert_eq!(at(5), ["Disk almost full (nas) / 5% free / 5"]);
        assert!(at(6).is_empty() && at(5).is_empty() && at(40).is_empty());
        assert_eq!(at(3), ["Disk almost full (nas) / 3% free / 5"]);
    }

    #[tokio::test]
    async fn ends_are_told_one_by_one_or_counted() {
        let (hub, hook, mut w) = (hub_with(true), all_events("https://x"), Watcher::default());
        let end = |n: usize, ok| hub.announce(1, (0..n).map(|i| (format!("d{i}"), ok)).collect());
        end(1, true);
        assert!(w.look(&hook, &hub, 0).is_empty(), "what had already ended is not told");
        end(1, true);
        end(1, false);
        assert_eq!(titles(w.look(&hook, &hub, 0)), ["Finished on nas / d0 / 3", "Failed on nas / d0 / 4"]);
        end(40, true);
        assert_eq!(titles(w.look(&hook, &hub, 0)), ["Finished on nas / 40 downloads / 3"]);
        assert!(w.look(&hook, &hub, 0).is_empty());
        let failures = Webhook { completed: false, ..hook };
        end(2, true);
        end(1, false);
        assert_eq!(titles(w.look(&failures, &hub, 0)), ["Failed on nas / d0 / 4"]);
    }

    #[tokio::test]
    async fn a_failure_is_tried_again_and_a_refusal_is_not() {
        for (code, calls) in [(200, 1), (500, 3), (429, 3), (404, 1), (302, 1)] {
            let srv = MockServer::start().await;
            let answer = ResponseTemplate::new(code).insert_header("location", "/elsewhere");
            Mock::given(method("POST")).respond_with(answer).expect(calls).mount(&srv).await;
            let hook = Webhook { headers: "X-Key: s3cret\nContent-Type: a/b".into(), ..all_events(&srv.uri()) };
            hook.deliver(&http(), &message("é"), &[Duration::ZERO; 2]).await;
            let sent = &srv.received_requests().await.unwrap()[0];
            assert_eq!(
                (&sent.headers["x-key"], &sent.headers["content-type"]),
                (&"s3cret".parse().unwrap(), &"a/b".parse().unwrap())
            );
            srv.verify().await;
        }
        // The reason of a failure never gives the address away.
        let e = all_events("http://127.0.0.1:1/TOKEN").test().await.unwrap_err();
        assert!(!format!("{e:#}").contains("TOKEN"), "{e:#}");
    }
}

//! Search through Prowlarr and Jackett, which ask every indexer they know. The links they give hold their own API key,
//! which opens all of them: they stay on the server, and the pages only get a number. Hence no `Debug` on what holds one.
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use axum::body::Bytes;
use reqwest::{StatusCode, Url, header::LOCATION};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use crate::{
    clients::{
        files::{Upload, check_file, max_bytes, too_big},
        why,
    },
    hub::now_ms,
    i18n::{Msg, msg, told},
    store::{Kind, Store},
};

/// Both wait for their slowest indexer. Under the minute after which many reverse proxies give up on the page.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(50);
const TIMEOUT: Duration = Duration::from_secs(20);
/// A search is kept this long, for its results to be sorted and sent without asking the indexers again.
const KEPT: Duration = Duration::from_secs(30 * 60);
/// Searches kept, all accounts together and for each of them, and results kept of each.
const SEARCHES_MAX: usize = 20;
const SEARCHES_EACH: usize = 5;
/// Hundreds of indexers fit in it. Beyond, something else is answering.
const ANSWER_MAX: usize = 32 << 20;
const FOUND_MAX: usize = 1000;
pub const QUERY_MAX: usize = 200;
pub const NAME_MAX: usize = 50;

const SETTING: &str = "indexers";
/// The page waits no longer to know what each one gives, and asks again after a while.
const KINDS_TIMEOUT: Duration = Duration::from_millis(1500);
const KINDS_KEPT: Duration = Duration::from_secs(5 * 60);

/// Applications that know the indexers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum App {
    #[default]
    Prowlarr,
    Jackett,
}

impl App {
    pub const ALL: [App; 2] = [App::Prowlarr, App::Jackett];

    /// In the settings and the forms.
    pub fn code(self) -> &'static str {
        match self {
            App::Prowlarr => "prowlarr",
            App::Jackett => "jackett",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            App::Prowlarr => "Prowlarr",
            App::Jackett => "Jackett",
        }
    }

    /// Where it listens when nothing was changed.
    pub fn address(self) -> &'static str {
        match self {
            App::Prowlarr => "http://127.0.0.1:9696",
            App::Jackett => "http://127.0.0.1:9117",
        }
    }
}

/// One of them, as saved. There can be several of each.
#[derive(Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: i64,
    pub app: App,
    pub name: String,
    pub url: String,
    key: String,
}

/// One of them, as typed.
#[derive(Deserialize)]
pub struct Typed {
    /// The one being edited, for its key. Only read by the test.
    pub id: Option<i64>,
    #[serde(rename = "kind")]
    app: App,
    #[serde(default)]
    name: String,
    url: String,
    #[serde(default)]
    key: String,
}

#[derive(Clone)]
pub struct Found {
    pub title: String,
    pub indexer: String,
    /// What takes it: a torrent goes to qBittorrent, an NZB to SABnzbd.
    pub kind: Kind,
    pub size: u64,
    pub published_ms: i64,
    /// Torrents only, if the indexer says so.
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
    /// Never empty.
    pub topics: Vec<Topic>,
    /// Who gave it, and will give its file.
    pub source: Arc<Source>,
    link: String,
}

/// What a result is about: the well-known categories of the indexers, a few of their sub-categories apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    Movies,
    Tv,
    Anime,
    Music,
    Books,
    Games,
    Software,
    Adult,
    Other,
}

impl Topic {
    pub const ALL: [Topic; 9] = [
        Topic::Movies,
        Topic::Tv,
        Topic::Anime,
        Topic::Music,
        Topic::Books,
        Topic::Games,
        Topic::Software,
        Topic::Adult,
        Topic::Other,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Topic::Movies => "movies",
            Topic::Tv => "tv",
            Topic::Anime => "anime",
            Topic::Music => "music",
            Topic::Books => "books",
            Topic::Games => "games",
            Topic::Software => "software",
            Topic::Adult => "adult",
            Topic::Other => "other",
        }
    }

    pub fn parse(code: &str) -> Option<Topic> {
        Self::ALL.into_iter().find(|t| t.code() == code)
    }

    /// `None`: the category is the own of an indexer, from 100000 up, and says nothing.
    fn of(category: u32) -> Option<Topic> {
        Some(match category {
            5070 => Topic::Anime,
            // Audiobooks are under audio.
            3030 | 7000..=7999 => Topic::Books,
            // Consoles, then PC games, which are under software.
            1000..=1999 | 4050 => Topic::Games,
            2000..=2999 => Topic::Movies,
            3000..=3999 => Topic::Music,
            4000..=4999 => Topic::Software,
            5000..=5999 => Topic::Tv,
            6000..=6999 => Topic::Adult,
            _ => return None,
        })
    }

    /// What to ask the indexers for. `None`: everything, as what they file nowhere has no number.
    fn asked(self) -> Option<&'static [u32]> {
        Some(match self {
            Topic::Movies => &[2000],
            Topic::Tv => &[5000],
            Topic::Anime => &[5070],
            Topic::Music => &[3000],
            Topic::Books => &[7000, 3030],
            Topic::Games => &[1000, 4050],
            Topic::Software => &[4000],
            Topic::Adult => &[6000],
            Topic::Other => return None,
        })
    }

    /// A category comes with the one above it ("PC", then "PC/Games"), which then says nothing more.
    fn all_of(categories: &[u32]) -> Vec<Topic> {
        let precise = |c: u32| !c.is_multiple_of(1000) || !categories.iter().any(|o| *o != c && o / 1000 == c / 1000);
        let mut topics: Vec<_> = categories.iter().filter(|c| precise(**c)).filter_map(|c| Topic::of(*c)).collect();
        topics.sort();
        topics.dedup();
        if topics.is_empty() {
            topics.push(Topic::Other);
        }
        topics
    }
}

/// What a result turned into once asked for.
pub enum Got {
    /// For the instance to open, as a link pasted by hand.
    Link(String),
    File(Upload),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Category {
    id: u32,
}

/// One result, as Prowlarr writes it.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Release {
    title: Option<String>,
    indexer: Option<String>,
    protocol: String,
    size: f64,
    age_minutes: f64,
    seeders: Option<f64>,
    leechers: Option<f64>,
    categories: Option<Vec<Category>>,
    download_url: Option<String>,
    magnet_url: Option<String>,
}

impl Release {
    fn found(self, now: i64, source: &Arc<Source>) -> Option<Found> {
        let kind = match self.protocol.as_str() {
            "torrent" => Kind::Qbittorrent,
            "usenet" => Kind::Sabnzbd,
            _ => return None,
        };
        let link = [self.download_url, self.magnet_url].into_iter().flatten().find(|l| !l.is_empty())?;
        let count = |n: Option<f64>| n.filter(|n| *n >= 0.0 && kind == Kind::Qbittorrent).map(|n| n as u64);
        let categories: Vec<u32> = self.categories.unwrap_or_default().iter().map(|c| c.id).collect();
        Some(Found {
            title: self.title.unwrap_or_default(),
            indexer: self.indexer.unwrap_or_default(),
            kind,
            size: self.size as u64,
            published_ms: now.saturating_sub((self.age_minutes * 60_000.0) as i64),
            seeds: count(self.seeders),
            peers: count(self.leechers),
            topics: Topic::all_of(&categories),
            source: source.clone(),
            link,
        })
    }
}

/// What Jackett answers to a search.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JackettAnswer {
    results: Vec<serde_json::Value>,
    #[serde(default)]
    indexers: Vec<JackettIndexer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JackettIndexer {
    #[serde(default)]
    name: String,
    /// Several lines meant for its developers, which may hold an address: only whether there is one counts.
    #[serde(default)]
    error: Option<serde_json::Value>,
}

/// One result, as Jackett writes it. It only knows torrents.
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct JackettRelease {
    title: Option<String>,
    tracker: Option<String>,
    category: Option<Vec<u32>>,
    size: Option<f64>,
    publish_date: Option<String>,
    seeders: Option<f64>,
    /// Without the seeds, on this page of its API.
    peers: Option<f64>,
    link: Option<String>,
    magnet_uri: Option<String>,
}

impl JackettRelease {
    fn found(self, now: i64, source: &Arc<Source>) -> Option<Found> {
        let link = [self.link, self.magnet_uri].into_iter().flatten().find(|l| !l.is_empty())?;
        let count = |n: Option<f64>| n.filter(|n| *n >= 0.0).map(|n| n as u64);
        Some(Found {
            title: self.title.unwrap_or_default(),
            indexer: self.tracker.unwrap_or_default(),
            kind: Kind::Qbittorrent,
            size: self.size.unwrap_or_default() as u64,
            published_ms: self.publish_date.and_then(|d| date_ms(&d)).unwrap_or(now),
            seeds: count(self.seeders),
            peers: count(self.peers),
            topics: Topic::all_of(&self.category.unwrap_or_default()),
            source: source.clone(),
            link,
        })
    }
}

/// "2027-01-01T19:41:18.55+01:00", to the second.
fn date_ms(date: &str) -> Option<i64> {
    let n = |range: std::ops::Range<usize>| date.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (n(0..4)?, n(5..7)?, n(8..10)?);
    // Days since 1970, with years that start in March: the day added every four years is then the last.
    let y = if month <= 2 { year - 1 } else { year };
    let days =
        y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * ((month + 9) % 12) + 2) / 5 + day
            - 719_469;
    let zone = date.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let ahead = match zone.split_at_checked(1) {
        Some((sign @ ("+" | "-"), at)) => {
            let (h, m) = at.split_once(':')?;
            let minutes = h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?;
            if sign == "+" { minutes } else { -minutes }
        }
        _ => 0,
    };
    Some((days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)? - ahead * 60) * 1000)
}

fn parse_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).ok().filter(|u| ["http", "https"].contains(&u.scheme()) && u.has_host());
    url.ok_or_else(|| anyhow!(msg!("the URL must start with http:// or https://")))
}

impl Typed {
    /// Checks what was typed. A key left blank is the saved one, but only for the same server:
    /// otherwise typing another address would be enough to get it sent there.
    pub fn checked(self, known: Option<&Source>) -> Result<Source> {
        let url = parse_url(&self.url)?;
        let mut key = self.key.trim().to_string();
        if key.is_empty() {
            let Some(known) = known else { bail!(msg!("the API key is missing")) };
            if parse_url(&known.url).ok().is_none_or(|u| u.origin() != url.origin()) {
                bail!(msg!("the address has changed: enter the API key again"));
            }
            key = known.key.clone();
        }
        let name = match self.name.trim() {
            "" => self.app.name(),
            name => name,
        };
        Ok(Source {
            id: known.map_or(0, |k| k.id),
            app: self.app,
            name: name.chars().take(NAME_MAX).collect(),
            url: self.url.trim().trim_end_matches('/').to_string(),
            key,
        })
    }
}

/// Results, and what went wrong beside them.
pub struct Answer {
    pub found: Vec<Found>,
    pub notes: Vec<String>,
}

impl Source {
    pub fn all(store: &Store) -> Result<Vec<Source>> {
        Ok(store.setting(SETTING)?.map(|json| serde_json::from_str(&json)).transpose()?.unwrap_or_default())
    }

    pub fn any(store: &Store) -> bool {
        Source::all(store).is_ok_and(|all| !all.is_empty())
    }

    pub fn get(store: &Store, id: i64) -> Result<Source> {
        let source = Source::all(store)?.into_iter().find(|s| s.id == id);
        Ok(source.ok_or_else(|| msg!("This indexer no longer exists"))?)
    }

    /// Whatever its name.
    pub fn same_server(&self, other: &Source) -> bool {
        (self.id, self.app, &self.url, &self.key) == (other.id, other.app, &other.url, &other.key)
    }

    /// The list is saved whole: one change at a time.
    fn change(store: &Store, change: impl FnOnce(&mut Vec<Source>) -> Result<()>) -> Result<()> {
        static CHANGING: Mutex<()> = Mutex::new(());
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        // Unreadable, they are entered again.
        let mut all = Source::all(store).unwrap_or_default();
        change(&mut all)?;
        store.set_setting(SETTING, &serde_json::to_string(&all)?)
    }

    pub fn add(store: &Store, typed: Typed) -> Result<()> {
        let mut new = typed.checked(None)?;
        Source::change(store, |all| {
            // Never that of one removed: results may still come from it.
            new.id = all.iter().map(|s| s.id + 1).fold(now_ms(), i64::max);
            all.push(new);
            Ok(())
        })
    }

    pub fn update(store: &Store, id: i64, typed: Typed) -> Result<()> {
        Source::change(store, |all| {
            let known = all.iter_mut().find(|s| s.id == id).ok_or_else(|| msg!("This indexer no longer exists"))?;
            *known = typed.checked(Some(known))?;
            Ok(())
        })
    }

    pub fn remove(store: &Store, id: i64) -> Result<()> {
        Source::change(store, |all| {
            all.retain(|s| s.id != id);
            Ok(())
        })
    }

    /// A redirect is never followed: it would lead to the site of an indexer, or show the key to another server.
    fn http() -> Result<reqwest::Client> {
        Ok(reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT).build()?)
    }

    async fn ask(&self, path: &str, query: &[(&str, &str)], timeout: Duration) -> Result<Bytes> {
        let app = &self.name;
        let mut asked = Self::http()?.get(format!("{}{path}", self.url)).query(query).timeout(timeout);
        asked = match self.app {
            // In the address, the key would end up in access logs.
            App::Prowlarr => asked.header("X-Api-Key", &self.key),
            // Which takes it nowhere else.
            App::Jackett => asked.query(&[("apikey", &self.key)]),
        };
        let mut answer = asked.send().await.map_err(|e| self.unreachable(e))?;
        match answer.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!(msg!("{0} refuses the API key", app)),
            // Prowlarr, when no indexer of this type is there, or when they all failed a moment ago.
            StatusCode::BAD_REQUEST => bail!(msg!("No indexer of {0} can answer this search for now", app)),
            s if s.is_success() => {}
            s => bail!(msg!("{0} answered HTTP {1}", app, s.as_u16())),
        }
        self.body(&mut answer, ANSWER_MAX).await?.ok_or_else(|| self.unlike())
    }

    /// None beyond `max` bytes.
    async fn body(&self, answer: &mut reqwest::Response, max: usize) -> Result<Option<Bytes>> {
        let mut data = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(|e| self.unreachable(e))? {
            if data.len() + part.len() > max {
                return Ok(None);
            }
            data.extend_from_slice(&part);
        }
        Ok(Some(data.into()))
    }

    fn read<T: serde::de::DeserializeOwned>(&self, body: &[u8]) -> Result<T> {
        serde_json::from_slice(body).map_err(|_| self.unlike())
    }

    fn unlike(&self) -> anyhow::Error {
        anyhow!(msg!("this address does not answer like {0}", self.app.name()))
    }

    /// Number of indexers that a search asks.
    pub async fn test(&self) -> Result<u64> {
        #[derive(Deserialize)]
        struct Indexer {
            enable: bool,
        }
        match self.app {
            App::Prowlarr => {
                let list: Vec<Indexer> = self.read(&self.ask("/api/v1/indexer", &[], TIMEOUT).await?)?;
                Ok(list.iter().filter(|i| i.enable).count() as u64)
            }
            App::Jackett => {
                let path = "/api/v2.0/indexers/all/results/torznab/api";
                let body = self.ask(path, &[("t", "indexers"), ("configured", "true")], TIMEOUT).await?;
                let text = String::from_utf8_lossy(&body);
                // Its only way to refuse the key here.
                if text.contains("<error code=\"100\"") {
                    bail!(msg!("{0} refuses the API key", self.name));
                }
                if !text.contains("<indexers") {
                    return Err(self.unlike());
                }
                Ok(text.matches("<indexer ").count() as u64)
            }
        }
    }

    /// What its enabled indexers give. Empty: none is enabled.
    async fn kinds(&self) -> Result<Vec<Kind>> {
        #[derive(Deserialize)]
        struct Indexer {
            enable: bool,
            protocol: String,
        }
        if self.app == App::Jackett {
            return Ok(vec![Kind::Qbittorrent]);
        }
        let list: Vec<Indexer> = self.read(&self.ask("/api/v1/indexer", &[], KINDS_TIMEOUT).await?)?;
        let has = |protocol: &str| list.iter().any(|i| i.enable && i.protocol == protocol);
        let all = [("torrent", Kind::Qbittorrent), ("usenet", Kind::Sabnzbd)];
        Ok(all.into_iter().filter(|(p, _)| has(p)).map(|(_, kind)| kind).collect())
    }

    /// In a task of its own, which knows nothing of the language of the page.
    async fn search(self: Arc<Self>, query: &str, scope: &Scope) -> Result<(Vec<Found>, Option<Msg>)> {
        let now = now_ms();
        let categories: Option<Vec<_>> = scope.topics.iter().map(|t| t.asked()).collect();
        let categories: Vec<String> = categories.unwrap_or_default().concat().iter().map(u32::to_string).collect();
        // One that can't be read takes none of the others away.
        match self.app {
            App::Prowlarr => {
                let mut fields = vec![("query", query), ("type", "search")];
                match scope.kind {
                    Some(Kind::Sabnzbd) => fields.push(("indexerIds", "-1")),
                    Some(Kind::Qbittorrent) => fields.push(("indexerIds", "-2")),
                    None => {}
                }
                fields.extend(categories.iter().map(|c| ("categories", c.as_str())));
                let list: Vec<serde_json::Value> =
                    self.read(&self.ask("/api/v1/search", &fields, SEARCH_TIMEOUT).await?)?;
                let found =
                    list.into_iter().filter_map(|r| serde_json::from_value::<Release>(r).ok()?.found(now, &self));
                Ok((found.collect(), None))
            }
            App::Jackett => {
                let mut fields = vec![("Query", query)];
                fields.extend(categories.iter().map(|c| ("Category[]", c.as_str())));
                let body = self.ask("/api/v2.0/indexers/all/results", &fields, SEARCH_TIMEOUT).await?;
                let answer: JackettAnswer = self.read(&body)?;
                let list = answer.results.into_iter();
                let found = list.filter_map(|r| serde_json::from_value::<JackettRelease>(r).ok()?.found(now, &self));
                let failed = answer.indexers.into_iter().filter(|i| i.error.as_ref().is_some_and(|e| !e.is_null()));
                let failed: Vec<String> = failed.map(|i| i.name).collect();
                let note = (!failed.is_empty())
                    .then(|| msg!("These indexers of {0} failed: {1}", self.name, failed.join(", ")));
                Ok((found.collect(), note))
            }
        }
    }

    /// Asks for a result. What comes is the file of a torrent, or a redirect: to a magnet link, or to the site of the
    /// indexer, always so for an NZB. Oxydeck does not open that one, it hands it over.
    pub async fn fetch(&self, found: &Found) -> Result<Got> {
        let app = &self.name;
        if found.link.to_ascii_lowercase().starts_with("magnet:") {
            return Ok(Got::Link(found.link.clone()));
        }
        // Whatever the address in the link, only the saved one is called.
        let link = Url::parse(&found.link).map_err(|_| anyhow!(msg!("{0} gave no link for this result", app)))?;
        let mut url = parse_url(&self.url)?;
        url.set_path(link.path());
        url.set_query(link.query());
        let mut answer = Self::http()?.get(url).send().await.map_err(|e| self.unreachable(e))?;
        match answer.status() {
            s if s.is_redirection() => {
                // The names in a magnet link are not always plain ASCII.
                let to = answer.headers().get(LOCATION).map(|l| String::from_utf8_lossy(l.as_bytes()).into_owned());
                return Ok(Got::Link(to.ok_or_else(|| msg!("{0} gave no link for this result", app))?));
            }
            StatusCode::TOO_MANY_REQUESTS => bail!(msg!("The download limit of this indexer is reached")),
            // The second one is Jackett, when the site of the indexer no longer has it.
            StatusCode::GONE | StatusCode::NOT_FOUND => bail!(msg!("This result is no longer available")),
            s if !s.is_success() => bail!(msg!("{0} answered HTTP {1}", app, s.as_u16())),
            _ => {}
        }
        let data = self.body(&mut answer, max_bytes(found.kind)).await?.ok_or_else(|| too_big(found.kind))?;
        if data.starts_with(b"magnet:") {
            return Ok(Got::Link(String::from_utf8_lossy(&data).trim().to_string()));
        }
        let extension = if found.kind == Kind::Qbittorrent { "torrent" } else { "nzb" };
        // A "/" in a title is not a folder.
        let name = format!("{}.{extension}", found.title.replace(['/', '\\'], " "));
        Ok(Got::File(check_file(found.kind, &name, data)?))
    }

    /// Without the address, which may hold the key.
    fn unreachable(&self, e: reqwest::Error) -> anyhow::Error {
        if e.is_timeout() {
            return anyhow!(msg!("{0} takes too long to answer", self.name));
        }
        anyhow!(msg!("{0} can't be reached: {1}", self.name, why(e)))
    }
}

/// Asks all of them at once. One that fails is told beside the results of the others.
pub async fn search(mut sources: Vec<Source>, query: &str, scope: &Scope) -> Result<Answer> {
    if sources.is_empty() {
        bail!(msg!("No indexer is set"));
    }
    sources.retain(|s| scope.sources.is_empty() || scope.sources.contains(&s.id));
    if scope.kind == Some(Kind::Sabnzbd) {
        sources.retain(|s| s.app != App::Jackett);
        if sources.is_empty() {
            bail!(msg!("Jackett only finds torrents"));
        }
    }
    let asked = Arc::new((query.to_string(), scope.clone()));
    let mut asking = JoinSet::new();
    for (n, source) in sources.into_iter().enumerate() {
        let asked = asked.clone();
        asking.spawn(async move { (n, Arc::new(source).search(&asked.0, &asked.1).await) });
    }
    let mut answers = asking.join_all().await;
    answers.sort_by_key(|(n, _)| *n);
    let mut all = Answer { found: Vec::new(), notes: Vec::new() };
    let (mut answered, mut failed) = (false, None);
    for (_, answer) in answers {
        match answer {
            Ok(a) => {
                answered = true;
                all.found.extend(a.0);
                all.notes.extend(a.1.map(|note| note.to_string()));
            }
            Err(e) => {
                all.notes.push(told(&e));
                failed = failed.or(Some(e));
            }
        }
    }
    if let (false, Some(e)) = (answered, failed) {
        return Err(e);
    }
    all.found.sort_by_key(|f| Order::default().rank(f));
    all.found.truncate(FOUND_MAX);
    Ok(all)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    /// The most shared first; an NZB has none, and comes by date after them.
    #[default]
    Seeds,
    Peers,
    Size,
    Date,
}

impl Order {
    pub fn code(self) -> &'static str {
        match self {
            Order::Seeds => "seeds",
            Order::Peers => "peers",
            Order::Size => "size",
            Order::Date => "date",
        }
    }

    pub fn parse(code: &str) -> Order {
        [Order::Peers, Order::Size, Order::Date].into_iter().find(|o| o.code() == code).unwrap_or_default()
    }

    /// The largest first, in every order.
    pub fn rank(self, f: &Found) -> std::cmp::Reverse<(i64, i64)> {
        let first = match self {
            Order::Seeds => f.seeds.map_or(-1, |s| s as i64),
            Order::Peers => f.peers.map_or(-1, |p| p as i64),
            Order::Size => f.size as i64,
            Order::Date => f.published_ms,
        };
        std::cmp::Reverse((first, f.published_ms))
    }
}

/// What to show of the results, and in which order. Nothing chosen: all of them.
#[derive(Default)]
pub struct Filter {
    pub kind: Option<Kind>,
    /// Any of them.
    pub topics: Vec<Topic>,
    /// Any of these Prowlarr and Jackett.
    pub sources: Vec<i64>,
    /// At least that many. An NZB has none, so either leaves it out.
    pub seeds: u64,
    pub peers: u64,
    pub order: Order,
}

impl Filter {
    /// Whatever the topics and the sources.
    pub fn fits(&self, f: &Found) -> bool {
        let enough = |n: Option<u64>, min: u64| min == 0 || n.is_some_and(|n| n >= min);
        self.kind.is_none_or(|k| k == f.kind) && enough(f.seeds, self.seeds) && enough(f.peers, self.peers)
    }

    pub fn from(&self, f: &Found) -> bool {
        self.sources.is_empty() || self.sources.contains(&f.source.id)
    }

    pub fn about(&self, f: &Found) -> bool {
        self.topics.is_empty() || f.topics.iter().any(|t| self.topics.contains(t))
    }
}

/// What the indexers were asked for. Nothing chosen: everything.
#[derive(Clone, Default)]
pub struct Scope {
    pub kind: Option<Kind>,
    pub topics: Vec<Topic>,
    pub sources: Vec<i64>,
}

impl Scope {
    /// `only`: the one kind that the instances of the account take, if there is only one.
    pub fn new(filter: &Filter, only: Option<Kind>) -> Scope {
        let all = filter.topics.contains(&Topic::Other);
        let topics = if all { Vec::new() } else { filter.topics.clone() };
        Scope { kind: only.or(filter.kind), topics, sources: filter.sources.clone() }
    }

    /// Everything the filter lets through was asked for.
    pub fn covers(&self, filter: &Filter) -> bool {
        fn all<T: PartialEq>(asked: &[T], wanted: &[T]) -> bool {
            asked.is_empty() || !wanted.is_empty() && wanted.iter().all(|w| asked.contains(w))
        }
        all(&self.topics, &filter.topics)
            && all(&self.sources, &filter.sources)
            && (self.kind.is_none() || self.kind == filter.kind)
    }
}

pub struct Search {
    pub id: u64,
    /// Only the account that searched gets the results.
    account: String,
    at: Instant,
    pub query: String,
    pub scope: Scope,
    /// What went wrong, if anything did.
    pub notes: Vec<String>,
    pub found: Vec<Found>,
}

/// What a source gives, and when it was asked.
type Known = (Source, Vec<Kind>, Instant);

/// The last searches, in memory only.
#[derive(Clone, Default)]
pub struct Searches {
    known: Arc<Mutex<Vec<Known>>>,
    kept: Arc<Mutex<(u64, VecDeque<Arc<Search>>)>>,
}

impl Searches {
    /// Asks the sources what they give, unless it was done lately.
    pub async fn learn(&self, sources: &[Source]) {
        let mut asking = JoinSet::new();
        {
            let mut known = self.known.lock().unwrap();
            known.retain(|(k, ..)| sources.iter().any(|s| s.same_server(k)));
            for source in sources {
                if !known.iter().any(|(k, _, at)| k.same_server(source) && at.elapsed() < KINDS_KEPT) {
                    let source = source.clone();
                    asking.spawn(async move { (source.kinds().await.unwrap_or_default(), source) });
                }
            }
        }
        for (kinds, source) in asking.join_all().await {
            let mut known = self.known.lock().unwrap();
            known.retain(|(k, ..)| k.id != source.id);
            known.push((source, kinds, Instant::now()));
        }
    }

    /// Both for one that did not say.
    pub fn kinds(&self, source: &Source) -> Vec<Kind> {
        if source.app == App::Jackett {
            return vec![Kind::Qbittorrent];
        }
        let known = self.known.lock().unwrap();
        let kinds = known.iter().find(|(k, ..)| k.same_server(source)).map(|(_, kinds, _)| kinds.clone());
        kinds.filter(|k| !k.is_empty()).unwrap_or_else(|| vec![Kind::Qbittorrent, Kind::Sabnzbd])
    }

    pub fn keep(&self, account: &str, query: &str, scope: Scope, answer: Answer) -> Arc<Search> {
        let mut kept = self.kept.lock().unwrap();
        // Never a number given before a restart: a page may still ask for it.
        kept.0 = (kept.0 + 1).max(now_ms() as u64);
        let (account, query) = (account.to_string(), query.to_string());
        let search = Arc::new(Search {
            id: kept.0,
            account,
            at: Instant::now(),
            query,
            scope,
            notes: answer.notes,
            found: answer.found,
        });
        kept.1.retain(|s| s.at.elapsed() < KEPT);
        // The oldest of this account first: one that searches a lot does not take the results of the others.
        let theirs = |s: &Arc<Search>| s.account == search.account;
        if kept.1.iter().filter(|s| theirs(s)).count() >= SEARCHES_EACH {
            let oldest = kept.1.iter().position(theirs);
            oldest.and_then(|n| kept.1.remove(n));
        } else if kept.1.len() >= SEARCHES_MAX {
            kept.1.pop_front();
        }
        kept.1.push_back(search.clone());
        search
    }

    pub fn get(&self, account: &str, id: u64) -> Result<Arc<Search>> {
        let kept = self.kept.lock().unwrap();
        let search = kept.1.iter().find(|s| s.id == id && s.account == account && s.at.elapsed() < KEPT);
        Ok(search.cloned().ok_or_else(|| msg!("These results are too old: search again"))?)
    }

    /// `item`: the number of the search and that of the result, as the page got them ("3-12").
    pub fn item(&self, account: &str, item: &str) -> Result<Found> {
        let (search, n) = item
            .split_once('-')
            .and_then(|(s, n)| Some((s.parse().ok()?, n.parse::<usize>().ok()?)))
            .ok_or_else(|| msg!("Invalid download identifier"))?;
        let search = self.get(account, search)?;
        Ok(search.found.get(n).cloned().ok_or_else(|| msg!("Invalid download identifier"))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_give_their_topics() {
        for (categories, topics) in [
            (&[2000, 2040][..], &[Topic::Movies][..]),
            (&[2000], &[Topic::Movies]),
            (&[4000, 4050], &[Topic::Games]),
            (&[4000, 4050, 100123], &[Topic::Games]),
            // As Prowlarr 3.2 gives a PC game: its own numbers, and "Other" for a category it does not know.
            (&[4000, 104_000, 4050, 104_050, 8000, 200_401], &[Topic::Games]),
            (&[4010, 4050], &[Topic::Games, Topic::Software]),
            (&[3000, 3030], &[Topic::Books]),
            (&[5000, 5070], &[Topic::Anime]),
            (&[7030, 5040], &[Topic::Tv, Topic::Books]),
            (&[8010], &[Topic::Other]),
            (&[100123], &[Topic::Other]),
            (&[], &[Topic::Other]),
        ] {
            assert_eq!(Topic::all_of(categories), topics, "{categories:?}");
        }
    }
    #[test]
    fn one_account_does_not_take_the_searches_of_another() {
        let searches = Searches::default();
        let keep =
            |who: &str| searches.keep(who, "q", Scope::default(), Answer { found: Vec::new(), notes: Vec::new() }).id;
        let theirs = keep("b");
        let mine: Vec<_> = (0..SEARCHES_MAX + 5).map(|_| keep("a")).collect();
        assert!(searches.get("b", theirs).is_ok());
        assert!(searches.get("a", theirs).is_err());
        let left = mine.iter().filter(|id| searches.get("a", **id).is_ok()).count();
        assert_eq!(left, SEARCHES_EACH);
        assert!(searches.get("a", *mine.last().unwrap()).is_ok());
    }
    #[test]
    fn dates_of_jackett() {
        for (date, ms) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T12:00:00.123+00:00", 951_825_600_000),
            ("2026-12-31T23:59:59+01:00", 1_798_757_999_000),
            ("2027-01-01T19:41:18.5569381-05:30", 1_798_852_278_000),
        ] {
            assert_eq!(date_ms(date), Some(ms), "{date}");
        }
        assert_eq!(date_ms("yesterday"), None);
    }
}

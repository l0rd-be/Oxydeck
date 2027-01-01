//! Search through Prowlarr, which asks every indexer it knows. The links it gives hold its own API key, which opens all
//! of it: they stay on the server, and the pages only get a number. Hence no `Debug` in this file.
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow, bail};
use axum::body::Bytes;
use reqwest::{StatusCode, Url, header::LOCATION};
use serde::{Deserialize, Serialize};

use crate::{
    clients::{
        files::{Upload, check_file, max_bytes, too_big},
        why,
    },
    hub::now_ms,
    i18n::msg,
    store::{Kind, Store},
};

const SETTING: &str = "prowlarr";
pub const ADDRESS: &str = "http://127.0.0.1:9696";
/// Prowlarr waits for its slowest indexer. Under the minute after which many reverse proxies give up on the page.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(50);
const TIMEOUT: Duration = Duration::from_secs(20);
/// A search is kept this long, for its results to be sorted and sent without asking the indexers again.
const KEPT: Duration = Duration::from_secs(30 * 60);
/// Searches kept, all accounts together, and results kept of each.
const SEARCHES_MAX: usize = 20;
const FOUND_MAX: usize = 1000;
pub const QUERY_MAX: usize = 200;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Prowlarr {
    pub url: String,
    pub key: String,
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
    fn found(self, now: i64) -> Option<Found> {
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
            published_ms: now - (self.age_minutes * 60_000.0) as i64,
            seeds: count(self.seeders),
            peers: count(self.leechers),
            topics: Topic::all_of(&categories),
            link,
        })
    }
}

fn parse_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).ok().filter(|u| ["http", "https"].contains(&u.scheme()) && u.has_host());
    url.ok_or_else(|| anyhow!(msg!("the URL must start with http:// or https://")))
}

impl Prowlarr {
    pub fn saved(store: &Store) -> Result<Option<Prowlarr>> {
        Ok(store.setting(SETTING)?.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn save(&self, store: &Store) -> Result<()> {
        store.set_setting(SETTING, &serde_json::to_string(self)?)
    }

    pub fn forget(store: &Store) -> Result<()> {
        store.delete_setting(SETTING)
    }

    /// Checks what was typed. A key left blank is the saved one, but only for the same server:
    /// otherwise typing another address would be enough to get it sent there.
    pub fn checked(self, known: Option<&Prowlarr>) -> Result<Prowlarr> {
        let url = parse_url(&self.url)?;
        let mut key = self.key.trim().to_string();
        if key.is_empty() {
            let Some(known) = known else { bail!(msg!("the API key is missing")) };
            if parse_url(&known.url).ok().is_none_or(|u| u.origin() != url.origin()) {
                bail!(msg!("the address has changed: enter the API key again"));
            }
            key = known.key.clone();
        }
        Ok(Prowlarr { url: self.url.trim().trim_end_matches('/').to_string(), key })
    }

    /// A redirect is never followed: it would lead to the site of an indexer, or show the key to another server.
    fn http() -> Result<reqwest::Client> {
        Ok(reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT).build()?)
    }

    /// The key goes in a header: in the address, it would end up in access logs.
    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<T> {
        let asked = Self::http()?.get(format!("{}{path}", self.url)).query(query).timeout(timeout);
        let answer = asked.header("X-Api-Key", &self.key).send().await.map_err(unreachable)?;
        match answer.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!(msg!("Prowlarr refuses the API key")),
            // Its answer when none of this type is there, or when they all failed a moment ago.
            StatusCode::BAD_REQUEST => bail!(msg!("No indexer of Prowlarr can answer this search for now")),
            s if s.is_success() => {}
            s => bail!(msg!("Prowlarr answered HTTP {0}", s.as_u16())),
        }
        let body = answer.bytes().await.map_err(unreachable)?;
        serde_json::from_slice(&body).map_err(|_| anyhow!(msg!("this address does not answer like Prowlarr")))
    }

    /// Number of indexers that a search asks.
    pub async fn test(&self) -> Result<u64> {
        #[derive(Deserialize)]
        struct Indexer {
            enable: bool,
        }
        let list: Vec<Indexer> = self.ask("/api/v1/indexer", &[], TIMEOUT).await?;
        Ok(list.iter().filter(|i| i.enable).count() as u64)
    }

    pub async fn search(&self, query: &str, scope: &Scope) -> Result<Vec<Found>> {
        let mut fields = vec![("query", query), ("type", "search")];
        match scope.kind {
            Some(Kind::Sabnzbd) => fields.push(("indexerIds", "-1")),
            Some(Kind::Qbittorrent) => fields.push(("indexerIds", "-2")),
            None => {}
        }
        let categories: Option<Vec<_>> = scope.topics.iter().map(|t| t.asked()).collect();
        let categories: Vec<String> = categories.unwrap_or_default().concat().iter().map(u32::to_string).collect();
        fields.extend(categories.iter().map(|c| ("categories", c.as_str())));
        let list: Vec<serde_json::Value> = self.ask("/api/v1/search", &fields, SEARCH_TIMEOUT).await?;
        let now = now_ms();
        // One that can't be read takes none of the others away.
        let read = list.into_iter().filter_map(|r| serde_json::from_value::<Release>(r).ok()?.found(now));
        let mut found: Vec<Found> = read.collect();
        found.sort_by_key(|f| Order::default().rank(f));
        found.truncate(FOUND_MAX);
        Ok(found)
    }

    /// Asks Prowlarr for a result. It gives the file of a torrent, or a redirect: to a magnet link, or to the site of
    /// the indexer, always so for an NZB. Oxydeck does not open that one, it hands it over.
    pub async fn fetch(&self, found: &Found) -> Result<Got> {
        if found.link.to_ascii_lowercase().starts_with("magnet:") {
            return Ok(Got::Link(found.link.clone()));
        }
        // Whatever the address in the link, only the saved Prowlarr is called.
        let link = Url::parse(&found.link).map_err(|_| anyhow!(msg!("Prowlarr gave no link for this result")))?;
        let mut url = parse_url(&self.url)?;
        url.set_path(link.path());
        url.set_query(link.query());
        let mut answer = Self::http()?.get(url).send().await.map_err(unreachable)?;
        match answer.status() {
            s if s.is_redirection() => {
                // The names in a magnet link are not always plain ASCII.
                let to = answer.headers().get(LOCATION).map(|l| String::from_utf8_lossy(l.as_bytes()).into_owned());
                return Ok(Got::Link(to.ok_or_else(|| msg!("Prowlarr gave no link for this result"))?));
            }
            StatusCode::TOO_MANY_REQUESTS => bail!(msg!("The download limit of this indexer is reached")),
            StatusCode::GONE => bail!(msg!("This result is no longer available")),
            s if !s.is_success() => bail!(msg!("Prowlarr answered HTTP {0}", s.as_u16())),
            _ => {}
        }
        let max = max_bytes(found.kind);
        let mut data = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(unreachable)? {
            if data.len() + part.len() > max {
                bail!(too_big(found.kind));
            }
            data.extend_from_slice(&part);
        }
        if data.starts_with(b"magnet:") {
            return Ok(Got::Link(String::from_utf8_lossy(&data).trim().to_string()));
        }
        let extension = if found.kind == Kind::Qbittorrent { "torrent" } else { "nzb" };
        // A "/" in a title is not a folder.
        let name = format!("{}.{extension}", found.title.replace(['/', '\\'], " "));
        Ok(Got::File(check_file(found.kind, &name, Bytes::from(data))?))
    }
}

/// Without the address, which may hold the key.
fn unreachable(e: reqwest::Error) -> anyhow::Error {
    if e.is_timeout() {
        return anyhow!(msg!("Prowlarr takes too long to answer"));
    }
    anyhow!(msg!("Prowlarr can't be reached: {0}", why(e)))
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
    /// At least that many. An NZB has none, so either leaves it out.
    pub seeds: u64,
    pub peers: u64,
    pub order: Order,
}

impl Filter {
    /// Whatever the topics.
    pub fn fits(&self, f: &Found) -> bool {
        let enough = |n: Option<u64>, min: u64| min == 0 || n.is_some_and(|n| n >= min);
        self.kind.is_none_or(|k| k == f.kind) && enough(f.seeds, self.seeds) && enough(f.peers, self.peers)
    }

    pub fn about(&self, f: &Found) -> bool {
        self.topics.is_empty() || f.topics.iter().any(|t| self.topics.contains(t))
    }
}

/// What the indexers were asked for. Nothing chosen: everything.
#[derive(Default)]
pub struct Scope {
    pub kind: Option<Kind>,
    pub topics: Vec<Topic>,
}

impl Scope {
    /// `only`: the one kind that the instances of the account take, if there is only one.
    pub fn new(filter: &Filter, only: Option<Kind>) -> Scope {
        let all = filter.topics.contains(&Topic::Other);
        Scope { kind: only.or(filter.kind), topics: if all { Vec::new() } else { filter.topics.clone() } }
    }

    /// Everything the filter lets through was asked for.
    pub fn covers(&self, filter: &Filter) -> bool {
        let topics = self.topics.is_empty()
            || !filter.topics.is_empty() && filter.topics.iter().all(|t| self.topics.contains(t));
        topics && (self.kind.is_none() || self.kind == filter.kind)
    }
}

pub struct Search {
    pub id: u64,
    /// Only the account that searched gets the results.
    account: String,
    at: Instant,
    pub query: String,
    pub scope: Scope,
    pub found: Vec<Found>,
}

/// The last searches, in memory only.
#[derive(Clone, Default)]
pub struct Searches {
    kept: Arc<Mutex<(u64, VecDeque<Arc<Search>>)>>,
}

impl Searches {
    pub fn keep(&self, account: &str, query: &str, scope: Scope, found: Vec<Found>) -> Arc<Search> {
        let mut kept = self.kept.lock().unwrap();
        kept.0 += 1;
        let (account, query) = (account.to_string(), query.to_string());
        let search = Arc::new(Search { id: kept.0, account, at: Instant::now(), query, scope, found });
        kept.1.retain(|s| s.at.elapsed() < KEPT);
        if kept.1.len() >= SEARCHES_MAX {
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
}

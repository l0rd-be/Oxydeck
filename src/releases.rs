//! Latest published version of SABnzbd, qBittorrent and Oxydeck, read from GitHub to flag an update.
//! A background task fills a cache; pages only read it and never wait for GitHub.
//! The request says nothing about the installation: no account, no version, no instance name.
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use anyhow::Result;
use reqwest::header;
use serde::Deserialize;

use crate::options;
use crate::store::{Kind, Store};

/// GitHub allows 60 requests per hour without an account: we make at most six, and only on failure.
const FRESH: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Page of the release on GitHub.
    pub url: String,
}

struct Entry {
    next_check: Instant,
    release: Option<Release>,
}

#[derive(Clone)]
pub struct Releases {
    http: reqwest::Client,
    api: String,
    /// By repository, "owner/project".
    cache: Arc<RwLock<HashMap<String, Entry>>>,
}

/// GitHub repository of a tracked software.
pub fn repo(kind: Kind) -> &'static str {
    match kind {
        Kind::Sabnzbd => "sabnzbd/sabnzbd",
        Kind::Qbittorrent => "qbittorrent/qBittorrent",
    }
}

/// "owner/project", if the address is that of a GitHub repository.
pub fn github_repo(address: &str) -> Option<&str> {
    let repo = address.strip_prefix("https://github.com/")?.trim_end_matches('/').trim_end_matches(".git");
    let (owner, name) = repo.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains(['/', '?', '#'])).then_some(repo)
}

/// Oxydeck version to compare: a development binary counts as the version it is preparing.
pub fn installed() -> &'static str {
    crate::VERSION.split("-dev").next().unwrap_or_default()
}

impl Releases {
    pub fn new(http: reqwest::Client) -> Self {
        Releases { http, api: "https://api.github.com".into(), cache: Default::default() }
    }

    /// Latest known version; `None` until GitHub has answered.
    pub fn latest(&self, repo: &str) -> Option<Release> {
        self.cache.read().unwrap().get(repo)?.release.clone()
    }

    /// Watches only the software in use, and Oxydeck if its repository address is known.
    /// A newly added instance is picked up within a minute.
    pub async fn watch(self, store: Arc<Store>, repository: String) {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            for repo in watched(&store, &repository) {
                self.refresh(&repo).await;
            }
        }
    }

    /// Queries GitHub if the cache is stale. A failure keeps the version already known.
    async fn refresh(&self, repo: &str) {
        if self.cache.read().unwrap().get(repo).is_some_and(|e| Instant::now() < e.next_check) {
            return;
        }
        let found = self.fetch(repo).await.unwrap_or_else(|e| {
            tracing::info!("latest version of {repo} unknown: {e:#}");
            None
        });
        let next_check = Instant::now() + if found.is_some() { FRESH } else { RETRY };
        let mut cache = self.cache.write().unwrap();
        let known = cache.remove(repo).and_then(|e| e.release);
        cache.insert(repo.into(), Entry { next_check, release: found.or(known) });
    }

    async fn fetch(&self, repo: &str) -> Result<Option<Release>> {
        #[derive(Deserialize)]
        struct Latest {
            tag_name: String,
            html_url: String,
        }
        let request = self.http.get(format!("{}/repos/{repo}/releases/latest", self.api));
        let request =
            request.header(header::USER_AGENT, "oxydeck").header(header::ACCEPT, "application/vnd.github+json");
        let latest: Latest = request.send().await?.error_for_status()?.json().await?;
        let version = latest.tag_name.trim_start_matches("release-").trim_start_matches('v').to_string();
        // The link ends up in the page: it must lead to the project, and nowhere else.
        let ours = latest.html_url.starts_with(&format!("https://github.com/{repo}/"));
        Ok((ours && parse(&version).is_some()).then_some(Release { version, url: latest.html_url }))
    }

    #[cfg(test)]
    pub fn set(&self, repo: &str, version: &str) {
        let release =
            Release { version: version.into(), url: format!("https://github.com/{repo}/releases/tag/{version}") };
        self.cache
            .write()
            .unwrap()
            .insert(repo.into(), Entry { next_check: Instant::now() + FRESH, release: Some(release) });
    }
}

/// Repositories to query. Without an address, nothing is requested for Oxydeck.
fn watched(store: &Store, repository: &str) -> Vec<String> {
    // Checks turned off in the settings: no request, for any software.
    if !options::updates(store) {
        return vec![];
    }
    let used = store.list().unwrap_or_default();
    let kinds =
        [Kind::Sabnzbd, Kind::Qbittorrent].into_iter().filter(|k| used.iter().any(|i| i.enabled && i.kind == *k));
    kinds.map(|k| repo(k).to_string()).chain(github_repo(repository).map(String::from)).collect()
}

/// `Some(true)` if `latest` is newer than `installed`; `None` if either is unreadable.
pub fn is_newer(latest: &str, installed: &str) -> Option<bool> {
    Some(parse(latest)? > parse(installed)?)
}

/// Numbers, then rank and number of the prerelease: 5.10 comes after 5.9, and 5.2.0 after 5.2.0RC1.
fn parse(version: &str) -> Option<(Vec<u64>, u8, u64)> {
    let v = version.trim().trim_start_matches('v').to_ascii_lowercase();
    let (numbers, rest) = v.split_at(v.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(v.len()));
    let mut numbers = numbers.trim_end_matches('.').split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u64>>>()?;
    // 5.2 and 5.2.0 are the same version.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    let separator = ['-', '.', '_', ' '];
    let rest = rest.trim_start_matches(separator);
    let (word, n) = rest.split_at(rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len()));
    let rank = match word {
        "a" | "alpha" => 0,
        "b" | "beta" => 1,
        "rc" => 2,
        "" if n.is_empty() => 3,
        _ => return None,
    };
    let n = n.trim_start_matches(separator);
    Some((numbers, rank, if n.is_empty() { 0 } else { n.parse().ok()? }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    #[test]
    fn versions_compare_as_numbers() {
        for (latest, installed, want) in [
            ("5.2.0", "5.1.3", Some(true)),
            ("5.10.0", "5.9.9", Some(true)),
            ("5.9.9", "5.10.0", Some(false)),
            ("5.2.0", "5.2.0", Some(false)),
            ("5.2", "5.2.0", Some(false)),
            ("5.2.1", "5.2", Some(true)),
            // A prerelease precedes the final version, never the reverse.
            ("5.2.0", "5.2.0RC1", Some(true)),
            ("5.2.0RC2", "5.2.0RC1", Some(true)),
            ("5.2.0rc1", "5.2.0Beta3", Some(true)),
            ("5.2.0", "5.3.0Alpha1", Some(false)),
            ("5.3.1", "v5.3.1", Some(false)),
            ("5.3.1", "5.4.0beta1", Some(false)),
            ("5.2.0", "develop", None),
            ("5.2.0", "", None),
            ("5.2.0", "5.2.0-dirty", None),
            ("nightly", "5.2.0", None),
        ] {
            assert_eq!(is_newer(latest, installed), want, "{latest} / {installed}");
        }
    }

    /// Otherwise no Oxydeck update would ever be flagged.
    #[test]
    fn our_own_version_can_be_compared() {
        assert!(parse(installed()).is_some(), "{}", crate::VERSION);
        assert_eq!(is_newer(installed(), installed()), Some(false), "the version being prepared is not an update");
    }

    #[test]
    fn nothing_is_asked_once_update_checks_are_off() {
        const REPO: &str = "https://github.com/exemple/oxydeck";
        let store = Store::in_memory(&[7; 32]).unwrap();
        assert_eq!(watched(&store, REPO), ["exemple/oxydeck"]);
        options::save_updates(&store, false).unwrap();
        assert!(watched(&store, REPO).is_empty());
        options::save_updates(&store, true).unwrap();
        assert_eq!(watched(&store, REPO), ["exemple/oxydeck"]);
    }

    #[test]
    fn oxydeck_is_watched_only_with_a_github_address() {
        for (address, repo) in [
            ("https://github.com/exemple/oxydeck", Some("exemple/oxydeck")),
            ("https://github.com/exemple/oxydeck.git", Some("exemple/oxydeck")),
            ("https://github.com/exemple/oxydeck/", Some("exemple/oxydeck")),
            ("", None),
            ("https://github.com/", None),
            ("https://github.com/exemple", None),
            ("https://github.com/exemple/oxydeck/issues", None),
            ("http://github.com/exemple/oxydeck", None),
            ("https://github.com.evil.example/exemple/oxydeck", None),
            ("https://gitlab.com/exemple/oxydeck", None),
        ] {
            assert_eq!(github_repo(address), repo, "{address}");
            assert_eq!(watched(&Store::in_memory(&[7; 32]).unwrap(), address), repo.into_iter().collect::<Vec<_>>());
        }
    }

    const QBIT: &str = "qbittorrent/qBittorrent";

    async fn github(status: u16, body: serde_json::Value) -> (MockServer, Releases) {
        let server = MockServer::start().await;
        Mock::given(path("/repos/qbittorrent/qBittorrent/releases/latest"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let releases = Releases { api: server.uri(), ..Releases::new(reqwest::Client::new()) };
        (server, releases)
    }

    #[tokio::test]
    async fn github_is_asked_once_and_told_nothing() {
        let url = "https://github.com/qbittorrent/qBittorrent/releases/tag/release-5.3.1";
        let (server, releases) = github(200, json!({"tag_name": "release-5.3.1", "html_url": url})).await;
        assert_eq!(releases.latest(QBIT), None);
        releases.refresh(QBIT).await;
        releases.refresh(QBIT).await;
        assert_eq!(releases.latest(QBIT), Some(Release { version: "5.3.1".into(), url: url.into() }));
        assert_eq!(releases.latest("sabnzbd/sabnzbd"), None);

        let asked = server.received_requests().await.unwrap();
        assert_eq!(asked.len(), 1, "the cache answers afterwards");
        assert_eq!(asked[0].headers["user-agent"], "oxydeck");
        assert!(
            asked[0].url.query().is_none()
                && !asked[0].headers.contains_key("authorization")
                && !asked[0].headers.contains_key("referer")
        );
    }

    #[tokio::test]
    async fn a_bad_answer_is_ignored_and_not_asked_again_at_once() {
        let page = "https://github.com/qbittorrent/qBittorrent/releases/tag/x";
        for (status, body) in [
            (403, json!({"message": "API rate limit exceeded"})),
            (200, json!({"message": "no version"})),
            (200, json!({"tag_name": "nightly", "html_url": page})),
            (200, json!({"tag_name": "release-9.9.9", "html_url": "javascript:alert(1)"})),
            (200, json!({"tag_name": "release-9.9.9", "html_url": "https://github.com/autre/projet/releases"})),
        ] {
            let (server, releases) = github(status, body.clone()).await;
            releases.refresh(QBIT).await;
            releases.refresh(QBIT).await;
            assert_eq!(releases.latest(QBIT), None, "{body}");
            assert_eq!(server.received_requests().await.unwrap().len(), 1, "{body}");
        }

        // A version already known survives a GitHub outage.
        let (_server, releases) = github(500, json!({})).await;
        releases.set(QBIT, "5.3.1");
        releases.cache.write().unwrap().get_mut(QBIT).unwrap().next_check = Instant::now();
        releases.refresh(QBIT).await;
        assert_eq!(releases.latest(QBIT).unwrap().version, "5.3.1");
    }
}

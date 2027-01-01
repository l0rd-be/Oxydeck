//! Search page: one request to Prowlarr per search, asked for by hand. Sending a result is in `downloads.rs`.
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use axum_extra::extract::{Form as ListForm, Query as ListQuery};
use serde::Deserialize;

use super::{
    AppState,
    access::Searching,
    account,
    downloads::answer,
    pages::nav,
    render,
    views::{FoundList, SearchPage, SendDialog},
};
use crate::{
    i18n::{msg, told},
    prowlarr::{Filter, Order, Prowlarr, QUERY_MAX, Scope, Topic},
    store::{Instance, Kind},
};

pub fn prowlarr(st: &AppState) -> anyhow::Result<Prowlarr> {
    Ok(Prowlarr::saved(&st.store)?.ok_or_else(|| msg!("Prowlarr is not set"))?)
}

/// The one kind that these instances take, if there is only one.
fn only(instances: &[Instance]) -> Option<Kind> {
    let first = instances.first()?.kind;
    instances.iter().all(|i| i.kind == first).then_some(first)
}

pub async fn page(Searching(instances): Searching, State(st): State<AppState>) -> Response {
    let set = matches!(Prowlarr::saved(&st.store), Ok(Some(_)));
    render(SearchPage { nav: nav(&st, "search"), set, only: only(&instances) })
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct SearchForm {
    q: String,
    /// Number of the search whose results are filtered.
    search: u64,
    sort: String,
    kind: String,
    topic: Vec<String>,
    seeds: u64,
    peers: u64,
}

impl SearchForm {
    fn filter(&self, only: Option<Kind>) -> Filter {
        let kind = only.or(Kind::parse(&self.kind).ok());
        // Their lists are out of sight with the torrents.
        let least = |n: u64| if kind == Some(Kind::Sabnzbd) { 0 } else { n };
        Filter {
            kind,
            topics: self.topic.iter().filter_map(|t| Topic::parse(t)).collect(),
            seeds: least(self.seeds),
            peers: least(self.peers),
            order: Order::parse(&self.sort),
        }
    }
}

/// By POST: what is searched for stays out of access logs and of the history of the browser.
pub async fn search(
    Searching(instances): Searching,
    State(st): State<AppState>,
    ListForm(f): ListForm<SearchForm>,
) -> Response {
    let run = async {
        let q = f.q.trim();
        if q.is_empty() || q.chars().count() > QUERY_MAX {
            anyhow::bail!(msg!("Type what to search for, {0} characters at most", QUERY_MAX));
        }
        let only = only(&instances);
        let filter = f.filter(only);
        let scope = Scope::new(&filter, only);
        let mut found = prowlarr(&st)?.search(q, &scope).await?;
        // Nothing that no instance of this account could take.
        found.retain(|f| instances.iter().any(|i| i.kind == f.kind));
        let account = account::me().unwrap_or_default();
        anyhow::Ok(FoundList::new(&st.searches.keep(account.key(), q, scope, found), &filter))
    };
    render(run.await.unwrap_or_else(|e| FoundList::failed(told(&e))))
}

/// The same results, in another order or only some of them: the indexers are not asked again.
pub async fn results(
    Searching(instances): Searching,
    State(st): State<AppState>,
    ListQuery(f): ListQuery<SearchForm>,
) -> Response {
    // The filters can be chosen before the first search.
    if f.search == 0 {
        return StatusCode::NO_CONTENT.into_response();
    }
    let kept = st.searches.get(account::me().unwrap_or_default().key(), f.search);
    let list = kept.map(|kept| FoundList::new(&kept, &f.filter(only(&instances))));
    render(list.unwrap_or_else(|e| FoundList::failed(told(&e))))
}

#[derive(Deserialize)]
pub struct Chosen {
    #[serde(default)]
    item: String,
    /// The one chosen in the dialog, which comes again with its categories.
    instance: Option<i64>,
}

pub async fn send_dialog(
    Searching(instances): Searching,
    State(st): State<AppState>,
    Query(f): Query<Chosen>,
) -> Response {
    let run = async {
        let found = st.searches.item(account::me().unwrap_or_default().key(), &f.item)?;
        let fit: Vec<_> = instances.into_iter().filter(|i| i.kind == found.kind).collect();
        let chosen = fit.iter().find(|i| Some(i.id) == f.instance).or(fit.first());
        let chosen = chosen.ok_or_else(|| msg!("No instance can take this result"))?;
        // Without its categories, it can still be sent.
        let (categories, warning) = match async { st.hub.client(chosen)?.categories().await }.await {
            Ok(list) => (list, String::new()),
            Err(e) => (Vec::new(), told(&e)),
        };
        anyhow::Ok(SendDialog {
            item: f.item,
            title: found.title,
            indexer: found.indexer,
            chosen: chosen.id,
            instances: fit.iter().map(|i| (i.id, i.name.clone())).collect(),
            categories,
            warning,
        })
    };
    match run.await {
        Ok(dialog) => render(dialog),
        Err(e) => answer(Err(e)),
    }
}

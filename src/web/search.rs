//! Search page: one request to Prowlarr per search, asked for by hand. Sending a result is in `downloads.rs`.
use axum::{
    Form,
    extract::{Query, State},
    response::Response,
};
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
    prowlarr::{Order, Prowlarr, QUERY_MAX},
    store::Kind,
};

pub fn prowlarr(st: &AppState) -> anyhow::Result<Prowlarr> {
    Ok(Prowlarr::saved(&st.store)?.ok_or_else(|| msg!("Prowlarr is not set"))?)
}

pub async fn page(_: Searching, State(st): State<AppState>) -> Response {
    render(SearchPage { nav: nav(&st, "search"), set: matches!(Prowlarr::saved(&st.store), Ok(Some(_))) })
}

#[derive(Deserialize)]
pub struct SearchForm {
    #[serde(default)]
    q: String,
}

/// By POST: what is searched for stays out of access logs and of the history of the browser.
pub async fn search(
    Searching(instances): Searching,
    State(st): State<AppState>,
    Form(f): Form<SearchForm>,
) -> Response {
    let run = async {
        let q = f.q.trim();
        if q.is_empty() || q.chars().count() > QUERY_MAX {
            anyhow::bail!(msg!("Type what to search for, {0} characters at most", QUERY_MAX));
        }
        let mut found = prowlarr(&st)?.search(q).await?;
        // Nothing that no instance of this account could take.
        found.retain(|f| instances.iter().any(|i| i.kind == f.kind));
        let account = account::me().unwrap_or_default();
        let kept = st.searches.keep(account.key(), q, found);
        anyhow::Ok(FoundList::new(kept.id, q, &kept.found, Order::default(), None))
    };
    render(run.await.unwrap_or_else(|e| FoundList::failed(told(&e))))
}

#[derive(Deserialize)]
pub struct ShownForm {
    #[serde(default)]
    search: u64,
    #[serde(default)]
    sort: String,
    #[serde(default)]
    kind: String,
}

/// The same results, in another order or of one kind: the indexers are not asked again.
pub async fn results(_: Searching, State(st): State<AppState>, Query(f): Query<ShownForm>) -> Response {
    let kept = st.searches.get(account::me().unwrap_or_default().key(), f.search);
    let list = kept.map(|kept| {
        FoundList::new(kept.id, &kept.query, &kept.found, Order::parse(&f.sort), Kind::parse(&f.kind).ok())
    });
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

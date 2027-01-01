//! Adding a link or a file, deleting from the queue or a torrent, retrying a failed download.
//! Like the account routes, these answer with a plain message, which `dialogs.js` displays: 200 if done, 422 otherwise.
use axum::{
    Form, Json,
    extract::{Multipart, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::{Semaphore, SemaphorePermit};

use super::{
    AppState,
    access::Controllable,
    account,
    pages::{settle, snapshot_status},
    render,
    views::{CategoryDialog, TrackersDialog},
};
use crate::{
    clients::{
        Client, QueueItem, Status, check_link,
        files::{MAX_BYTES, check_file, max_bytes, too_big},
    },
    i18n::{msg, t, tn, told},
    indexers::{Got, Source},
    store::{Instance, Kind},
};

pub fn answer(result: anyhow::Result<String>) -> Response {
    match result {
        Ok(text) => text.into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, told(&e)).into_response(),
    }
}

#[derive(Deserialize)]
pub struct DeleteForm {
    #[serde(default)]
    item: String,
    /// "true": the files too. Missing or anything else: they stay.
    #[serde(default)]
    data: String,
}

pub async fn delete(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<DeleteForm>,
) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.delete(&f.item, f.data == "true").await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(match (inst.kind, f.data == "true") {
            (Kind::Qbittorrent, true) => t!("Torrent and data deleted"),
            (Kind::Qbittorrent, false) => t!("Torrent deleted"),
            (Kind::Sabnzbd, true) => t!("Download and files deleted"),
            (Kind::Sabnzbd, false) => t!("Download deleted"),
        })
    };
    answer(run.await)
}

#[derive(Serialize)]
struct QueueIds {
    ids: Vec<String>,
    /// Their number, as the dialog shows it.
    count: String,
}

/// What the whole queue holds right now, for the dialog that empties it.
pub async fn queue_ids(State(st): State<AppState>, Controllable(inst): Controllable) -> Response {
    match async { st.hub.client(&inst)?.queue_ids().await }.await {
        Ok(ids) => {
            let count = tn!(ids.len() as u64, "{0} download|{0} downloads", ids.len());
            Json(QueueIds { ids, count }).into_response()
        }
        Err(e) => answer(Err(e)),
    }
}

#[derive(Deserialize)]
pub struct ClearForm {
    /// The identifiers the dialog was opened with, all or those ticked, separated by commas: a download added since then
    /// stays.
    #[serde(default)]
    items: String,
    #[serde(default)]
    data: String,
}

pub async fn clear_queue(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ClearForm>,
) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        let ids: Vec<String> = f.items.split(',').map(str::to_string).collect();
        let result = client.clear(&ids, f.data == "true").await;
        settle(&st, &inst, &client, |_| true).await;
        match (inst.kind, result?) {
            (Kind::Qbittorrent, (0, 0)) => anyhow::bail!(msg!("These torrents no longer exist in qBittorrent")),
            (Kind::Qbittorrent, (removed, 0)) => {
                Ok(tn!(removed as u64, "{0} torrent deleted|{0} torrents deleted", removed))
            }
            (Kind::Qbittorrent, (removed, left)) => {
                anyhow::bail!(msg!("Deleted: {0}, still in qBittorrent: {1}", removed, left))
            }
            (_, (0, 0)) => anyhow::bail!(msg!("These downloads are no longer in the queue")),
            (_, (removed, 0)) => Ok(tn!(removed as u64, "{0} download deleted|{0} downloads deleted", removed)),
            (_, (removed, left)) => anyhow::bail!(msg!("Deleted: {0}, still in the queue: {1}", removed, left)),
        }
    };
    answer(run.await)
}

pub async fn clear_history(State(st): State<AppState>, Controllable(inst): Controllable) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.clear_history().await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(t!("History cleared"))
    };
    answer(run.await)
}

#[derive(Deserialize)]
pub struct ItemForm {
    #[serde(default)]
    item: String,
}

/// The password of an archive, as typed. Empty: none.
fn given(password: &str) -> Option<&str> {
    Some(password).filter(|p| !p.is_empty())
}

/// No `Debug` here, for the password.
#[derive(Deserialize)]
pub struct RetryForm {
    #[serde(default)]
    item: String,
    #[serde(default)]
    password: String,
}

pub async fn retry(State(st): State<AppState>, Controllable(inst): Controllable, Form(f): Form<RetryForm>) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.retry(&f.item, given(&f.password)).await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(t!("Download restarted"))
    };
    answer(run.await)
}

/// The state of a torrent follows a moment later: waited for, so that the list shows the check.
pub async fn recheck(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ItemForm>,
) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.recheck(&f.item).await?;
        settle(&st, &inst, &client, |s| s.item(&f.item).is_none_or(|q| q.status.starts_with("checking"))).await;
        Ok(t!("Check started"))
    };
    answer(run.await)
}

/// Asked only when the dialog opens.
pub async fn trackers(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Query(f): Query<ItemForm>,
) -> Response {
    match async { st.hub.client(&inst)?.contacts(&f.item).await }.await {
        Ok(contacts) => render(TrackersDialog { id: inst.id, instance: inst.name, item: f.item, contacts }),
        Err(e) => answer(Err(e)),
    }
}

pub async fn contact_trackers(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ItemForm>,
) -> Response {
    let run = async {
        st.hub.client(&inst)?.reannounce(&f.item).await?;
        Ok(t!("Request sent to the trackers"))
    };
    answer(run.await)
}

/// Categories offered when adding.
pub async fn categories(State(st): State<AppState>, Controllable(inst): Controllable) -> Response {
    match async { st.hub.client(&inst)?.categories().await }.await {
        Ok(list) => Json(list).into_response(),
        Err(e) => answer(Err(e)),
    }
}

/// The download as last read, or that it is gone.
fn listed(st: &AppState, inst: &Instance, id: &str) -> anyhow::Result<QueueItem> {
    let read = st.hub.snapshot(inst.id).and_then(|s| s.status);
    match (read.and_then(|s| s.item(id).cloned()), inst.kind) {
        (Some(item), _) => Ok(item),
        (None, Kind::Qbittorrent) => anyhow::bail!(msg!("This torrent no longer exists in qBittorrent")),
        (None, Kind::Sabnzbd) => anyhow::bail!(msg!("This download is no longer in the queue")),
    }
}

pub async fn category_dialog(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Query(f): Query<ItemForm>,
) -> Response {
    let run = async {
        let item = listed(&st, &inst, &f.item)?;
        let mut list = st.hub.client(&inst)?.categories().await?;
        let current = item.category.unwrap_or_default();
        // Removed from the software since: still the one it has.
        if !current.is_empty() && !list.contains(&current) {
            list.push(current.clone());
        }
        let is_qbit = inst.kind == Kind::Qbittorrent;
        anyhow::Ok(CategoryDialog {
            id: inst.id,
            instance: inst.name.clone(),
            is_qbit,
            item: item.id,
            name: item.name,
            current,
            list,
        })
    };
    match run.await {
        Ok(dialog) => render(dialog),
        Err(e) => answer(Err(e)),
    }
}

#[derive(Deserialize)]
pub struct CategoryForm {
    #[serde(default)]
    item: String,
    /// Empty: none.
    category: String,
}

pub async fn set_category(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<CategoryForm>,
) -> Response {
    let run = async {
        let wanted = Some(f.category.clone()).filter(|c| !c.is_empty());
        // Left as it was: SABnzbd would still put back the priority of the category.
        if listed(&st, &inst, &f.item)?.category != wanted {
            let client = st.hub.client(&inst)?;
            client.set_category(&f.item, known_category(&client, &f.category).await?).await?;
            settle(&st, &inst, &client, |s| s.item(&f.item).is_none_or(|q| q.category == wanted)).await;
        }
        Ok(t!("Category changed"))
    };
    answer(run.await)
}

/// No `Debug` here: the link often contains a personal key, it must end up in no log.
#[derive(Deserialize)]
pub struct AddForm {
    #[serde(default)]
    link: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    password: String,
}

fn shown_ids(status: &Status) -> Vec<String> {
    status.queue.iter().chain(&status.complete).map(|q| q.id.clone()).collect()
}

async fn known_category<'a>(client: &Client, name: &'a str) -> anyhow::Result<Option<&'a str>> {
    if name.is_empty() {
        return Ok(None);
    }
    if !client.categories().await?.iter().any(|known| known == name) {
        anyhow::bail!(msg!("Unknown category"));
    }
    Ok(Some(name))
}

/// One file, with the fields that come before it. No `Debug`, for the same reason as `AddForm`.
#[derive(Default)]
struct FileForm {
    category: String,
    password: String,
    /// Files already accepted from the same selection.
    sent: u32,
    /// Others follow: the instance is read again only after the last one.
    more: bool,
    file: Option<(String, axum::body::Bytes)>,
}

async fn read_file_form(inst: &Instance, mut form: Multipart) -> anyhow::Result<FileForm> {
    let failed = |e: axum::extract::multipart::MultipartError| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => too_big(inst.kind),
        _ => msg!("Upload interrupted"),
    };
    let mut out = FileForm::default();
    while let Some(mut field) = moving(form.next_field()).await?.map_err(failed)? {
        let name = field.name().unwrap_or_default().to_string();
        let file = field.file_name().unwrap_or_default().to_string();
        let mut data = Vec::new();
        while let Some(part) = moving(field.chunk()).await?.map_err(failed)? {
            data.extend_from_slice(&part);
        }
        let text = |data: Vec<u8>| String::from_utf8_lossy(&data).into_owned();
        match name.as_str() {
            "category" => out.category = text(data),
            "password" => out.password = text(data),
            "sent" => out.sent = text(data).parse().unwrap_or(0),
            "more" => out.more = true,
            "file" if out.file.is_none() => out.file = Some((file, data.into())),
            _ => anyhow::bail!(msg!("Upload interrupted")),
        }
    }
    Ok(out)
}

/// The next piece of an upload, unless nothing comes any more.
async fn moving<T>(next: impl Future<Output = T>) -> anyhow::Result<T> {
    Ok(tokio::time::timeout(STALLED, next).await.map_err(|_| msg!("Upload interrupted"))?)
}

/// Files are held in memory until they are handed over: together they never take more than the largest one alone,
/// counted in MB. Small ones pass side by side, the others wait for their turn before they are read.
const ROOM_MB: u32 = (MAX_BYTES >> 20) as u32 + 1;
static ROOM: Semaphore = Semaphore::const_new(ROOM_MB as usize);
/// A connection that stalls gives its room back, and so does one that lasts.
const STALLED: Duration = Duration::from_secs(30);
const READ_MAX: Duration = Duration::from_secs(600);

/// Room for a request, by the size it announces; without one, all of it.
fn weight(headers: &HeaderMap) -> u32 {
    let size = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    size.map_or(ROOM_MB, |b| (b >> 20).min(u64::from(ROOM_MB) - 1) as u32 + 1)
}

async fn room(headers: &HeaderMap) -> anyhow::Result<SemaphorePermit<'static>> {
    Ok(ROOM.acquire_many(weight(headers)).await?)
}

/// One file per request: each one gets its own answer, and a refusal stops none of the others.
pub async fn add_file(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    headers: HeaderMap,
    form: Multipart,
) -> Response {
    let run = async {
        let taken = room(&headers).await?;
        let form = tokio::time::timeout(READ_MAX, read_file_form(&inst, form))
            .await
            .map_err(|_| anyhow::anyhow!(msg!("Upload interrupted")))??;
        let (name, data) = form.file.unwrap_or_default();
        let file = check_file(inst.kind, &name, data)?;
        let client = st.hub.client(&inst)?;
        let category = known_category(&client, &form.category).await?;
        let before = snapshot_status(&st, &inst).map(|s| shown_ids(&s));
        client.add_file(&file, category, given(&form.password)).await?;
        drop((file, taken));
        if !form.more {
            settle(&st, &inst, &client, |s| before.as_ref() != Some(&shown_ids(s))).await;
        }
        let sent = form.sent.saturating_add(1);
        Ok(tn!(sent, "{0} file sent to {1}|{0} files sent to {1}", sent, inst.name))
    };
    answer(run.await)
}

pub async fn add(State(st): State<AppState>, Controllable(inst): Controllable, Form(f): Form<AddForm>) -> Response {
    let run = async {
        let link = check_link(inst.kind, &f.link)?;
        let client = st.hub.client(&inst)?;
        let category = known_category(&client, &f.category).await?;
        let before = snapshot_status(&st, &inst).map(|s| shown_ids(&s));
        client.add(link, category, given(&f.password)).await?;
        settle(&st, &inst, &client, |s| before.as_ref() != Some(&shown_ids(s))).await;
        Ok(t!("Link sent to {0}", inst.name))
    };
    answer(run.await)
}

#[derive(Deserialize)]
pub struct SendForm {
    /// Number of a result of the search.
    #[serde(default)]
    item: String,
    #[serde(default)]
    category: String,
}

/// Hands over a result of the search. The file comes through Oxydeck: the link of Prowlarr holds its key, which neither
/// the page nor the instance has to know.
pub async fn send_found(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<SendForm>,
) -> Response {
    let run = async {
        let found = st.searches.item(account::me().unwrap_or_default().key(), &f.item)?;
        if found.kind != inst.kind {
            anyhow::bail!(msg!("No instance can take this result"));
        }
        // Removed or changed since, its links could show its key to another server.
        if !Source::all(&st.store)?.iter().any(|s| s.same_server(&found.source)) {
            anyhow::bail!(msg!("These results are too old: search again"));
        }
        let client = st.hub.client(&inst)?;
        let category = known_category(&client, &f.category).await?;
        let before = snapshot_status(&st, &inst).map(|s| shown_ids(&s));
        let taken = ROOM.acquire_many((max_bytes(inst.kind) >> 20) as u32 + 1).await?;
        match found.source.fetch(&found).await? {
            Got::Link(link) => client.add(check_link(inst.kind, &link)?, category, None).await?,
            Got::File(file) => client.add_file(&file, category, None).await?,
        }
        drop(taken);
        settle(&st, &inst, &client, |s| before.as_ref() != Some(&shown_ids(s))).await;
        Ok(t!("Sent to {0}", inst.name))
    };
    answer(run.await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_takes_room_by_its_size() {
        let weight = |size: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(size) = size {
                headers.insert(header::CONTENT_LENGTH, size.parse().unwrap());
            }
            super::weight(&headers)
        };
        assert_eq!(weight(Some("60000")), 1);
        assert_eq!(weight(Some(&(10 << 20).to_string())), 11);
        // The largest leaves no room for another of its size, and one that lies or says nothing takes it all.
        assert_eq!(weight(Some(&(MAX_BYTES + 1000).to_string())), ROOM_MB);
        for odd in [Some("99999999999"), Some("x"), None] {
            assert_eq!(weight(odd), ROOM_MB, "{odd:?}");
        }
    }
}

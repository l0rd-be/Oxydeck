//! Adding a link or a file, deleting from the queue or a torrent, retrying a failed download.
//! Like the account routes, these answer with a plain message, which `dialogs.js` displays: 200 if done, 422 otherwise.
use axum::{
    Form, Json,
    extract::{Multipart, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{
    AppState,
    access::Controllable,
    pages::{settle, snapshot_status},
};
use crate::{
    clients::{
        Client, Status, check_link,
        files::{check_file, too_big},
    },
    i18n::{msg, t, tn, told},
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

#[derive(Deserialize)]
pub struct RetryForm {
    #[serde(default)]
    item: String,
}

pub async fn retry(State(st): State<AppState>, Controllable(inst): Controllable, Form(f): Form<RetryForm>) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.retry(&f.item).await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(t!("Download restarted"))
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

/// No `Debug` here: the link often contains a personal key, it must end up in no log.
#[derive(Deserialize)]
pub struct AddForm {
    #[serde(default)]
    link: String,
    #[serde(default)]
    category: String,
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
    while let Some(field) = form.next_field().await.map_err(failed)? {
        match field.name().unwrap_or_default() {
            "category" => out.category = field.text().await.map_err(failed)?,
            "sent" => out.sent = field.text().await.map_err(failed)?.parse().unwrap_or(0),
            "more" => out.more = true,
            "file" if out.file.is_none() => {
                let name = field.file_name().unwrap_or_default().to_string();
                out.file = Some((name, field.bytes().await.map_err(failed)?));
            }
            _ => anyhow::bail!(msg!("Upload interrupted")),
        }
    }
    Ok(out)
}

/// One file per request: each one gets its own answer, and a refusal stops none of the others.
pub async fn add_file(State(st): State<AppState>, Controllable(inst): Controllable, form: Multipart) -> Response {
    let run = async {
        let form = read_file_form(&inst, form).await?;
        let (name, data) = form.file.unwrap_or_default();
        let file = check_file(inst.kind, &name, data)?;
        let client = st.hub.client(&inst)?;
        let category = known_category(&client, &form.category).await?;
        let before = snapshot_status(&st, &inst).map(|s| shown_ids(&s));
        client.add_file(&file, category).await?;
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
        client.add(link, category).await?;
        settle(&st, &inst, &client, |s| before.as_ref() != Some(&shown_ids(s))).await;
        Ok(t!("Link sent to {0}", inst.name))
    };
    answer(run.await)
}

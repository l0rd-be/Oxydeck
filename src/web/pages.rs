//! The pages about instances (dashboard, instance, list) and the actions on an instance.
use axum::{
    Form, Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{
    AppState,
    access::{Controllable, Manageable, ManagesInstances, Viewable, visible},
    account,
    downloads::answer,
    render,
    views::*,
};
use crate::authz::Action;
use crate::clients::{Client, ItemAction, Limit, Status};
use crate::hub::Snapshot;
use crate::i18n::{msg, t, told};
use crate::options;
use crate::prowlarr::Prowlarr;
use crate::releases::{self, Release};
use crate::store::{Instance, Kind, NewInstance};
use crate::units;

pub fn nav(st: &AppState, active: &'static str) -> Nav {
    let visible = visible(st).unwrap_or_default();
    let me = account::me().unwrap_or_default();
    let search =
        visible.iter().any(|i| i.enabled && me.can_control(i.id)) && matches!(Prowlarr::saved(&st.store), Ok(Some(_)));
    let instances = visible.into_iter().map(|i| {
        let (state, state_label) = state_of(&i, &st.hub.snapshot(i.id).unwrap_or_default());
        NavInstance { id: i.id, name: i.name, state, state_label }
    });
    Nav {
        active,
        instance: 0,
        instances: instances.collect(),
        search,
        me,
        look: account::look(),
        repository: st.repository.clone(),
        update: own_update(st),
    }
}

/// Oxydeck update to report to global admins: never an older or equal version, nor one this account has hidden.
pub fn own_update(st: &AppState) -> Option<OwnUpdate> {
    account::me().filter(|me| options::current().updates && me.can(Action::ManageSettings))?;
    let (Release { version, url }, label) = match &st.cfg.demo_release {
        Some(v) => (Release { version: v.clone(), url: "https://github.com/".into() }, t!("{0} (simulated)", v)),
        None => {
            let latest = st.releases.latest(releases::github_repo(&st.repository)?)?;
            let label = latest.version.clone();
            (latest, label)
        }
    };
    let hidden = account::hidden_update().is_some_and(|v| v == version);
    (!hidden && releases::is_newer(&version, releases::installed()) == Some(true)).then_some(OwnUpdate {
        version,
        label,
        url,
    })
}

pub fn server_error(e: anyhow::Error) -> Response {
    tracing::error!("{e:#}");
    (StatusCode::INTERNAL_SERVER_ERROR, t!("Internal error")).into_response()
}

fn card(st: &AppState, inst: &Instance) -> CardView {
    let latest = options::current().updates.then(|| st.releases.latest(releases::repo(inst.kind))).flatten();
    let mut card = CardView::new(inst, st.hub.snapshot(inst.id), latest);
    let me = account::me().unwrap_or_default();
    card.can_control = me.can_control(inst.id);
    // They can hold an address or a path of the server: not for every account.
    if me.can(Action::ManageInstances) && inst.enabled {
        let snap = st.hub.snapshot(inst.id).filter(|s| s.online);
        card.warnings = snap.and_then(|s| s.status?.warnings).unwrap_or(0);
    }
    card
}

fn stats(st: &AppState, inst: &Instance, flash: Option<String>) -> StatsData {
    let card = card(st, inst);
    StatsData { can_control: card.can_control, card, flash }
}

/// The whole page also serves its own updates: htmx only takes back the live parts.
pub async fn dashboard(State(st): State<AppState>) -> Response {
    let all: Vec<(Instance, Snapshot)> = match visible(&st) {
        Ok(list) => list
            .into_iter()
            .map(|i| {
                let snap = st.hub.snapshot(i.id).unwrap_or_default();
                (i, snap)
            })
            .collect(),
        Err(e) => return server_error(e),
    };
    render(DashboardPage {
        nav: nav(&st, "dashboard"),
        totals: Totals::new(&all),
        cards: all.iter().map(|(i, _)| card(&st, i)).collect(),
        add: AddView::new(all.iter().map(|(i, _)| i)),
        charted: all.iter().filter(|(i, _)| i.enabled).map(|(i, _)| i.id.to_string()).collect::<Vec<_>>().join(","),
    })
}

pub async fn stats_fragment(State(st): State<AppState>, Viewable(inst): Viewable) -> Response {
    render(StatsFragment { s: stats(&st, &inst, None) })
}

/// Which torrents to show, and which page of them.
#[derive(Clone, Deserialize, Default)]
pub struct QueueQuery {
    #[serde(default)]
    pub show: String,
    /// As received: anything but a number is the first page.
    #[serde(default)]
    pub page: String,
    /// Part of the name.
    #[serde(default)]
    pub q: String,
    /// The filters of the columns: "=" then the exact value, nothing after it for those that have none. Several are
    /// separated by commas: "=tv,=movies". Empty: no filter.
    #[serde(default)]
    pub cat: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub state: String,
}

impl QueueQuery {
    /// The name and the columns, as in an address.
    pub fn fields(&self) -> [(&'static str, &str); 5] {
        [("q", &self.q), ("state", &self.state), ("cat", &self.cat), ("tag", &self.tag), ("from", &self.from)]
    }

    /// Its filters with this list and this page, ready for an attribute.
    pub fn address(&self, show: &str, page: usize) -> String {
        let mut url = reqwest::Url::parse("http://localhost").expect("constant address");
        url.query_pairs_mut().append_pair("show", show).append_pair("page", &page.to_string());
        url.query_pairs_mut().extend_pairs(self.fields().iter().filter(|(_, value)| !value.is_empty()));
        url.query().unwrap_or_default().replace('&', "&amp;")
    }
}

pub async fn instance_page(
    State(st): State<AppState>,
    Viewable(inst): Viewable,
    Query(q): Query<QueueQuery>,
) -> Response {
    instance_screen(&st, &inst, &q, None)
}

/// The whole page also serves queue updates: htmx only takes back the live parts.
fn instance_screen(st: &AppState, inst: &Instance, q: &QueueQuery, flash: Option<String>) -> Response {
    let snap = st.hub.snapshot(inst.id).unwrap_or_default();
    let disk = snap.status.as_ref().filter(|_| snap.online).map(|s| DiskView::of(inst, s));
    render(InstancePage {
        nav: Nav { instance: inst.id, ..nav(st, "") },
        stats: stats(st, inst, None),
        disk: disk.unwrap_or_default(),
        queue: QueueList::new(inst, &snap.status.unwrap_or_default(), q),
        flash,
        add: AddView::new([inst]),
    })
}

// ---- Actions (pause, resume, limit): return the instance's up-to-date figures ----

#[derive(Deserialize)]
pub struct ActionForm {
    #[serde(default)]
    minutes: Option<String>,
    /// Limit, in the displayed unit: a preset…
    #[serde(default)]
    speed: Option<String>,
    /// The cross of a limit badge: removes it and answers in plain text.
    #[serde(default)]
    remove: Option<String>,
    /// `up` = upload limit (qBittorrent).
    #[serde(default)]
    dir: Option<String>,
    /// … or a typed value.
    #[serde(default)]
    custom: Option<String>,
}

async fn act(st: AppState, inst: Instance, f: impl AsyncFnOnce(&Client) -> anyhow::Result<()>) -> Response {
    let result = async {
        let client = st.hub.client(&inst)?;
        let result = f(&client).await;
        // Immediate poll so the screen reflects the action without waiting for the next tick.
        st.hub.record(inst.id, client.status().await);
        result
    }
    .await;
    render(StatsFragment { s: stats(&st, &inst, result.err().map(|e| told(&e))) })
}

pub async fn pause(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ActionForm>,
) -> Response {
    let minutes = f.minutes.and_then(|m| m.parse::<u32>().ok()).filter(|m| *m > 0);
    act(st, inst, async move |c| c.pause(minutes).await).await
}

pub async fn resume(State(st): State<AppState>, Controllable(inst): Controllable) -> Response {
    act(st, inst, async |c| c.resume().await).await
}

#[derive(Deserialize)]
pub struct ItemForm {
    item: String,
    action: String,
    /// What the page shows, to answer with the same.
    #[serde(flatten)]
    shown: QueueQuery,
}

/// Pause, resume or priority of a single download.
pub async fn queue_action(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ItemForm>,
) -> Response {
    let result = act_on_item(&st, &inst, &f).await;
    let page = instance_screen(&st, &inst, &f.shown, result.err().map(|e| told(&e)));
    // If the clicked row was replaced in the meantime, htmx no longer finds the queue's settings and would put the whole page there.
    ([("hx-reselect", "#queue > *"), ("hx-reswap", "innerHTML settle:0ms")], page).into_response()
}

async fn act_on_item(st: &AppState, inst: &Instance, f: &ItemForm) -> anyhow::Result<()> {
    let state = |s: &Status| s.item(&f.item).map(|q| (q.paused, q.priority));
    let Some(action) = ItemAction::parse(&f.action) else { anyhow::bail!(msg!("Unknown action")) };
    let client = st.hub.client(inst)?;
    let before = snapshot_status(st, inst).and_then(|s| state(&s));
    let result = client.act_on(&f.item, action).await;
    let acted = result.is_ok();
    settle(st, inst, &client, |s| !acted || state(s) != before).await;
    result
}

/// Last poll of an instance.
pub fn snapshot_status(st: &AppState, inst: &Instance) -> Option<std::sync::Arc<Status>> {
    st.hub.snapshot(inst.id)?.status
}

/// The warnings of SABnzbd, read when they are asked for.
pub async fn warnings(State(st): State<AppState>, Manageable(inst): Manageable) -> Response {
    match async { st.hub.client(&inst)?.warnings().await }.await {
        Ok(list) => render(WarningsDialog { id: inst.id, name: inst.name, list }),
        Err(e) => answer(Err(e)),
    }
}

pub async fn clear_warnings(State(st): State<AppState>, Manageable(inst): Manageable) -> Response {
    let run = async {
        let client = st.hub.client(&inst)?;
        client.clear_warnings().await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(t!("Warnings cleared"))
    };
    answer(run.await)
}

/// Polls the instance after an action, so the screen shows it without waiting for the next poll.
/// qBittorrent answers before having acted, and its state only follows at its next refresh, every 1.5 s: we wait for `done`, 2 s at most.
pub async fn settle(st: &AppState, inst: &Instance, client: &Client, done: impl Fn(&Status) -> bool) {
    let mut status = client.status().await;
    for _ in 0..5 {
        if inst.kind != Kind::Qbittorrent || status.as_ref().map_or(true, &done) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        status = client.status().await;
    }
    st.hub.record(inst.id, status);
}

/// A limit typed in the displayed unit, in bytes per second; empty or 0: none. Otherwise, what is wrong with it.
fn typed_speed(raw: &str) -> Result<Option<u64>, String> {
    let (raw, units) = (raw.trim().replace(',', "."), units::current());
    if raw.is_empty() || raw == "0" {
        return Ok(None);
    }
    match raw.parse::<f64>() {
        Ok(v) if v > 0.0 && v.is_finite() => Ok(Some(units.bps_from_mega(v))),
        _ => Err(t!("“{0}” isn't a speed in {1}", raw, units.speed_unit())),
    }
}

pub async fn limit(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<ActionForm>,
) -> Response {
    if f.remove.is_some() {
        return remove_limit(&st, &inst, f.dir.as_deref() == Some("up")).await;
    }
    let bps = match typed_speed(&f.speed.clone().or(f.custom.clone()).unwrap_or_default()) {
        Ok(bps) => bps,
        Err(flash) => return render(StatsFragment { s: stats(&st, &inst, Some(flash)) }),
    };
    let upload = f.dir.as_deref() == Some("up");
    act(st, inst, async move |c| if upload { c.set_upload_limit(bps).await } else { c.set_limit(bps).await }).await
}

#[derive(Deserialize)]
pub struct AltLimitsForm {
    /// Sent by a ticked box only.
    #[serde(default)]
    on: Option<String>,
}

/// The usual limits of qBittorrent, or its alternative ones.
pub async fn alt_limits(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<AltLimitsForm>,
) -> Response {
    let on = f.on.is_some();
    let result = async {
        let client = st.hub.client(&inst)?;
        let result = client.set_alt_limits(on).await;
        let acted = result.is_ok();
        settle(&st, &inst, &client, |s| !acted || s.alt_limits == Some(on)).await;
        result
    }
    .await;
    render(StatsFragment { s: stats(&st, &inst, result.err().map(|e| told(&e))) })
}

/// The values of the alternative limits, read when they are asked for.
pub async fn alt_values(State(st): State<AppState>, Controllable(inst): Controllable) -> Response {
    let typed = |l: Limit| if let Limit::Bps(bps) = l { units::current().speed_input(bps) } else { String::new() };
    match async { st.hub.client(&inst)?.alt_pair().await }.await {
        Ok((down, up)) => render(AltLimitsDialog { id: inst.id, name: inst.name, down: typed(down), up: typed(up) }),
        Err(e) => answer(Err(e)),
    }
}

#[derive(Deserialize)]
pub struct AltValuesForm {
    down: String,
    up: String,
}

pub async fn set_alt_values(
    State(st): State<AppState>,
    Controllable(inst): Controllable,
    Form(f): Form<AltValuesForm>,
) -> Response {
    let (down, up) = match (typed_speed(&f.down), typed_speed(&f.up)) {
        (Ok(down), Ok(up)) => (down, up),
        (Err(wrong), _) | (_, Err(wrong)) => return (StatusCode::UNPROCESSABLE_ENTITY, wrong).into_response(),
    };
    let run = async {
        let client = st.hub.client(&inst)?;
        client.set_alt_pair(down, up).await?;
        settle(&st, &inst, &client, |_| true).await;
        Ok(t!("Alternative limits saved"))
    };
    answer(run.await)
}

/// The limit is read again afterwards: "removed" only if the instance says so.
async fn remove_limit(st: &AppState, inst: &Instance, upload: bool) -> Response {
    let run = async {
        let client = st.hub.client(inst)?;
        if upload {
            client.set_upload_limit(None).await?
        } else {
            client.set_limit(None).await?
        }
        let status = client.status().await;
        let still = match &status {
            Ok(s) if upload => s.up_limit.as_ref().is_some_and(|l| *l != Limit::None),
            Ok(s) => s.limit != Limit::None,
            Err(_) => false,
        };
        let failed = status.as_ref().err().map(told);
        st.hub.record(inst.id, status);
        if let Some(e) = failed {
            anyhow::bail!(e);
        }
        if still {
            anyhow::bail!(msg!("The limit is still in force"));
        }
        Ok(t!("Limit removed"))
    };
    answer(run.await)
}

// ---- Metrics for the graphs ----

#[derive(Deserialize)]
pub struct MetricsQuery {
    since: Option<i64>,
}

pub async fn metrics(State(st): State<AppState>, Viewable(inst): Viewable, Query(q): Query<MetricsQuery>) -> Response {
    let samples = st.hub.samples_since(inst.id, q.since).unwrap_or_default();
    Json(json!({
        "epoch": st.hub.epoch(),
        "ts": samples.iter().map(|s| s.ts).collect::<Vec<_>>(),
        "speed": samples.iter().map(|s| s.speed_bps).collect::<Vec<_>>(),
        "up": samples.iter().map(|s| s.up_bps).collect::<Vec<_>>(),
        "every": samples.iter().map(|s| s.every).collect::<Vec<_>>(),
    }))
    .into_response()
}

// ---- History of a SABnzbd instance: qBittorrent has none, its complete torrents are in its list ----

#[derive(Deserialize, Default)]
pub struct HistoryQuery {
    #[serde(default)]
    q: String,
    page: Option<u64>,
    per: Option<String>,
}

pub async fn history(State(st): State<AppState>, Viewable(inst): Viewable, Query(hq): Query<HistoryQuery>) -> Response {
    history_list(&st, &inst, hq).await
}

/// Changes the number of rows per page, keeps it for later visits, and goes back to the first page.
pub async fn history_per_page(
    State(st): State<AppState>,
    Viewable(inst): Viewable,
    Form(f): Form<HistoryQuery>,
) -> Response {
    let per = account::per_page(f.per.as_deref());
    if let Err(e) = account::save_per_page(&st, per) {
        return server_error(e);
    }
    history_list(&st, &inst, HistoryQuery { page: None, per: Some(per.to_string()), ..f }).await
}

async fn history_list(st: &AppState, inst: &Instance, hq: HistoryQuery) -> Response {
    if inst.kind != Kind::Sabnzbd {
        return (StatusCode::UNPROCESSABLE_ENTITY, t!("Unknown action")).into_response();
    }
    let per = account::per_page(hq.per.as_deref());
    let mut page = hq.page.unwrap_or(1).clamp(1, 10_000);
    let read = async |page: u64| st.hub.client(inst)?.history((page - 1) * per, per, Some(hq.q.trim())).await;
    let mut got = read(page).await;
    // A search that no longer spans that many pages: the last one, rather than an empty list.
    if let Ok(last) = got.as_ref().map(|h| h.total.div_ceil(per).max(1))
        && page > last
    {
        page = last;
        got = read(page).await;
    }
    let (items, total, error) = match got {
        Ok(h) => (h.items, h.total, None),
        Err(e) => (vec![], 0, Some(told(&e))),
    };
    let control = account::me().unwrap_or_default().can_control(inst.id);
    render(HistoryList {
        id: inst.id,
        rows: items.iter().enumerate().map(|(n, h)| HistoryRow::new(h, n, control)).collect(),
        q: hq.q,
        per,
        total,
        page,
        pages: total.div_ceil(per).max(1),
        error,
    })
}

// ---- Instance management ----

pub async fn instances(_: ManagesInstances, State(st): State<AppState>) -> Response {
    match visible(&st) {
        Ok(list) => {
            let rows = list
                .iter()
                .map(|i| {
                    let c = card(&st, i);
                    InstanceRow {
                        id: i.id,
                        name: i.name.clone(),
                        kind: i.kind.label(),
                        url: i.base_url.clone(),
                        state: c.state,
                        state_label: c.state_label,
                    }
                })
                .collect();
            render(InstancesPage { nav: nav(&st, "instances"), rows })
        }
        Err(e) => server_error(e),
    }
}

/// Sent by the dialogs of dialogs.js: the form comes without the page around it, and the answer is a message.
fn in_dialog(headers: &HeaderMap) -> bool {
    headers.contains_key("x-dialog")
}

/// The form of an instance, in its dialog or, opened in a tab of its own, as a page.
fn instance_form(st: &AppState, headers: &HeaderMap, form: InstanceFields, error: Option<String>) -> Response {
    if in_dialog(headers) {
        render(InstanceDialog { form, error })
    } else {
        render(InstanceFormPage { nav: nav(st, "instances"), form, error })
    }
}

/// Answer to a saved form: a message in a dialog, otherwise the page to go to, or what `refused` shows.
fn respond(
    headers: &HeaderMap,
    saved: anyhow::Result<String>,
    done: String,
    refused: impl FnOnce(anyhow::Error) -> Response,
) -> Response {
    match saved {
        saved if in_dialog(headers) => answer(saved.map(|_| done)),
        Ok(page) => Redirect::to(&page).into_response(),
        Err(e) => refused(e),
    }
}

/// A disk size smaller than the free space of the last poll is wrong.
fn check_disk(st: &AppState, id: i64, size: Option<u64>) -> anyhow::Result<()> {
    let free = st.hub.snapshot(id).filter(|s| s.online).and_then(|s| s.status?.free_bytes);
    match free.zip(size) {
        Some((free, size)) if size < free => {
            anyhow::bail!(msg!("Disk size smaller than the free space ({0})", units::current().bytes(free)))
        }
        _ => Ok(()),
    }
}

pub async fn edit_instance(State(st): State<AppState>, headers: HeaderMap, Manageable(i): Manageable) -> Response {
    let (disk, disk_tera) = i.disk_bytes.map_or((String::new(), true), |b| units::current().disk_input(b));
    let error = check_disk(&st, i.id, i.disk_bytes).err().map(|e| told(&e));
    instance_form(
        &st,
        &headers,
        InstanceFields {
            id: Some(i.id),
            kind: i.kind.as_str().into(),
            name: i.name,
            url: i.base_url,
            username: i.username.unwrap_or_default(),
            enabled: i.enabled,
            disk,
            disk_tera,
        },
        error,
    )
}

#[derive(Deserialize)]
pub struct InstanceForm {
    kind: String,
    name: String,
    base_url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    secret: String,
    #[serde(default)]
    enabled: Option<String>,
    /// Disk size, for qBittorrent.
    #[serde(default)]
    disk: String,
    /// "g" or "t".
    #[serde(default)]
    disk_unit: String,
}

/// A field as typed, without the spaces around it that a copy often brings; `None` if nothing is left.
fn typed(field: &str) -> Option<String> {
    Some(field.trim()).filter(|t| !t.is_empty()).map(str::to_string)
}

impl InstanceForm {
    fn disk_bytes(&self) -> anyhow::Result<Option<u64>> {
        let raw = self.disk.trim();
        if raw.is_empty() || self.kind != Kind::Qbittorrent.as_str() {
            return Ok(None);
        }
        // A thousand peta at most: beyond that it is a typo, and the number would soon no longer fit in the database.
        match raw.replace(',', ".").parse::<f64>() {
            Ok(v) if v > 0.0 && v <= 1e6 => Ok(Some(units::current().disk_bytes(v, self.disk_unit != "g"))),
            _ => anyhow::bail!(msg!("“{0}” is not a disk size", raw)),
        }
    }

    fn to_new(&self) -> anyhow::Result<NewInstance> {
        Ok(NewInstance {
            kind: Kind::parse(&self.kind)?,
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            username: typed(&self.username),
            secret: typed(&self.secret),
            enabled: self.enabled.as_deref().is_some_and(|v| v == "on" || v == "true"),
            disk_bytes: self.disk_bytes()?,
        })
    }

    pub fn into_fields(self, id: Option<i64>) -> InstanceFields {
        InstanceFields {
            id,
            kind: self.kind,
            name: self.name,
            url: self.base_url,
            username: self.username,
            enabled: self.enabled.is_some(),
            disk_tera: self.disk_unit != "g",
            disk: self.disk,
        }
    }

    fn redisplay(self, st: &AppState, id: Option<i64>, error: String) -> Response {
        let page = InstanceFormPage { nav: nav(st, "instances"), form: self.into_fields(id), error: Some(error) };
        (StatusCode::UNPROCESSABLE_ENTITY, render(page)).into_response()
    }
}

fn sync_hub(st: &AppState, id: i64) {
    if let Ok(Some(inst)) = st.store.get(id) {
        st.hub.upsert(inst);
    }
}

/// Saves the instance and starts polling it.
pub fn create_from(st: &AppState, f: &InstanceForm) -> anyhow::Result<i64> {
    let id = st.store.create(f.to_new()?)?;
    sync_hub(st, id);
    Ok(id)
}

pub async fn create_instance(
    _: ManagesInstances,
    State(st): State<AppState>,
    headers: HeaderMap,
    Form(f): Form<InstanceForm>,
) -> Response {
    let created = create_from(&st, &f).map(|id| format!("/instances/{id}"));
    respond(&headers, created, t!("Instance added"), |e| answer(Err(e)))
}

pub async fn update_instance(
    State(st): State<AppState>,
    headers: HeaderMap,
    Manageable(Instance { id, .. }): Manageable,
    Form(f): Form<InstanceForm>,
) -> Response {
    let saved = f.to_new().and_then(|n| {
        check_disk(&st, id, n.disk_bytes)?;
        st.store.update(id, n)?;
        sync_hub(&st, id);
        Ok("/instances".into())
    });
    respond(&headers, saved, t!("Instance saved"), |e| f.redisplay(&st, Some(id), told(&e)))
}

pub async fn delete_instance(
    State(st): State<AppState>,
    headers: HeaderMap,
    Manageable(Instance { id, .. }): Manageable,
) -> Response {
    let deleted = st.store.delete(id).map(|()| {
        st.hub.remove(id);
        "/instances".into()
    });
    respond(&headers, deleted, t!("Instance deleted"), server_error)
}

#[derive(Deserialize)]
pub struct TestForm {
    #[serde(default)]
    id: Option<i64>,
    kind: String,
    base_url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    secret: String,
}

/// Tests a configuration without saving it; an empty secret reuses the one of the instance being edited.
pub async fn test_instance(_: ManagesInstances, State(st): State<AppState>, Form(f): Form<TestForm>) -> Response {
    let saved = f.id.and_then(|id| st.store.get(id).ok().flatten());
    let outcome = async {
        let (kind, base_url) = (Kind::parse(&f.kind)?, crate::store::normalize_url(&f.base_url)?);
        let secret = match (typed(&f.secret), &saved) {
            (None, Some(saved)) => saved.secret_for(kind, &base_url)?.to_string(),
            (secret, _) => secret.unwrap_or_default(),
        };
        let inst = Instance {
            id: 0,
            kind,
            name: String::new(),
            base_url,
            username: typed(&f.username),
            secret,
            enabled: true,
            disk_bytes: None,
        };
        let kind = inst.kind.label();
        Client::new(&inst, st.http.clone()).status().await.map(|s| (kind, s))
    }
    .await;
    render(match outcome {
        Ok((kind, s)) => TestResult::passed(t!("Connected"), Some(format!("{kind} {}", s.version).trim().to_string())),
        Err(e) => TestResult::failed(told(&e)),
    })
}

#[derive(Deserialize)]
pub struct EndsQuery {
    after: Option<u64>,
}

/// Downloads that just ended, for browser notifications, on the instances the account sees.
/// Without `after`, only the number to start from: what ended before the page opened is not announced.
pub async fn ends(State(st): State<AppState>, Query(q): Query<EndsQuery>) -> Response {
    st.hub.watch_ends();
    let list = match visible(&st) {
        Ok(l) => l,
        Err(e) => return server_error(e),
    };
    let (last, ends) = st.hub.ends_after(q.after);
    let items: Vec<_> = ends
        .into_iter()
        .filter_map(|e| {
            let inst = list.iter().find(|i| i.id == e.instance)?;
            let body = if e.ok { t!("Finished on {0}", inst.name) } else { t!("Failed on {0}", inst.name) };
            Some(json!({"seq": e.seq, "title": e.name, "body": body, "url": format!("/instances/{}", inst.id)}))
        })
        .collect();
    Json(json!({"epoch": st.hub.epoch(), "last": last, "items": items})).into_response()
}

/// Health probe: 200 "ok" if the database answers, 503 otherwise. Says nothing else about the installation.
pub async fn healthz(State(st): State<AppState>) -> Response {
    match st.store.ping() {
        Ok(()) => "ok".into_response(),
        Err(e) => {
            tracing::warn!("health check: database not answering: {e:#}");
            (StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response()
        }
    }
}

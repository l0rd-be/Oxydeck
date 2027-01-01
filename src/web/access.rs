//! Rights applied to requests. A handler doesn't load an instance by its ID: it receives it
//! from one of these extractors, already authorised. Role and instances are re-read from the database on every request (`account::identify`).
use axum::{
    extract::{FromRequestParts, Path},
    http::{StatusCode, request::Parts},
    response::{IntoResponse, Response},
};

use super::{AppState, account, pages::server_error};
use crate::{authz::Action, i18n::t, store::Instance};

fn forbidden() -> Response {
    (StatusCode::FORBIDDEN, t!("Insufficient rights")).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, t!("Instance not found")).into_response()
}

/// Instance from the address (`{id}`), if the account can perform `action` on it.
/// An instance it can't see answers like one that doesn't exist.
async fn instance(parts: &mut Parts, st: &AppState, action: Action) -> Result<Instance, Response> {
    let Ok(Path(id)) = Path::<i64>::from_request_parts(parts, st).await else { return Err(not_found()) };
    let access = account::me().unwrap_or_default().access;
    if !access.can_on(Action::View, id) {
        return Err(not_found());
    }
    let inst = st.store.get(id).map_err(server_error)?.ok_or_else(not_found)?;
    if access.can_on(action, id) { Ok(inst) } else { Err(forbidden()) }
}

macro_rules! on_instance {
    ($($(#[$doc:meta])* $name:ident: $action:ident),+ $(,)?) => {$(
        $(#[$doc])*
        pub struct $name(pub Instance);

        impl FromRequestParts<AppState> for $name {
            type Rejection = Response;
            async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, Response> {
                instance(parts, st, Action::$action).await.map($name)
            }
        }
    )+};
}

macro_rules! on_installation {
    ($($name:ident: $action:ident),+ $(,)?) => {$(
        pub struct $name;

        impl FromRequestParts<AppState> for $name {
            type Rejection = Response;
            async fn from_request_parts(_: &mut Parts, _: &AppState) -> Result<Self, Response> {
                if account::me().is_some_and(|me| me.can(Action::$action)) { Ok($name) } else { Err(forbidden()) }
            }
        }
    )+};
}

on_instance! {
    /// Instance to show.
    Viewable: View,
    /// Instance to control: pause, limits, queue.
    Controllable: Control,
    /// Instance to edit or delete.
    Manageable: ManageInstances,
}

on_installation! {
    ManagesInstances: ManageInstances,
    ManagesUsers: ManageUsers,
    ManagesSettings: ManageSettings,
}

/// Whoever can add downloads somewhere: the enabled instances it controls.
pub struct Searching(pub Vec<Instance>);

impl FromRequestParts<AppState> for Searching {
    type Rejection = Response;
    async fn from_request_parts(_: &mut Parts, st: &AppState) -> Result<Self, Response> {
        let access = account::me().unwrap_or_default().access;
        let mut list = visible(st).map_err(server_error)?;
        list.retain(|i| i.enabled && access.can_on(Action::Control, i.id));
        // A general admin may come before there is an instance.
        if list.is_empty() && !access.can(Action::ManageSettings) { Err(forbidden()) } else { Ok(Searching(list)) }
    }
}

/// Instances the account can see: every list, total and filter starts here.
pub fn visible(st: &AppState) -> anyhow::Result<Vec<Instance>> {
    let access = account::me().unwrap_or_default().access;
    Ok(st.store.list()?.into_iter().filter(|i| access.can_on(Action::View, i.id)).collect())
}

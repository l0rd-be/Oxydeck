//! First-run setup wizard: administrator account, then a first instance (optional).
use axum::{
    Form,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::PrivateCookieJar;
use serde::Deserialize;

use super::{
    AppState,
    access::ManagesInstances,
    account::look,
    auth,
    pages::{InstanceForm, create_from, server_error},
    render,
    views::{InstanceFields, SetupAccountPage, SetupInstancePage},
};

use crate::i18n::{t, told};

/// True as long as no account exists. An account set by the environment is enough to close the wizard.
/// On a database error, the wizard stays closed.
pub fn needed(st: &AppState) -> bool {
    !st.cfg.auth_none && !st.cfg.has_env_account() && st.store.count_users().is_ok_and(|n| n == 0)
}

fn account(username: String, error: Option<String>) -> Response {
    let status = if error.is_some() { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::OK };
    (status, render(SetupAccountPage { look: look(), username, error })).into_response()
}

pub async fn account_page(State(st): State<AppState>) -> Response {
    if needed(&st) { account(String::new(), None) } else { Redirect::to("/").into_response() }
}

#[derive(Deserialize)]
pub struct AccountForm {
    username: String,
    password: String,
    confirm: String,
}

pub async fn create_account(State(st): State<AppState>, jar: PrivateCookieJar, Form(f): Form<AccountForm>) -> Response {
    if !needed(&st) {
        return (StatusCode::FORBIDDEN, t!("The first setup is already done")).into_response();
    }
    if f.password != f.confirm {
        return account(f.username, Some(t!("the two passwords don't match")));
    }
    // `create_first_user` rechecks in the SQL query: two simultaneous submissions create only one account.
    let created =
        auth::hash_new(f.password).await.and_then(|hash| Ok((st.store.create_first_user(&f.username, &hash)?, hash)));
    match created {
        Ok((user, hash)) => {
            tracing::info!(%user, "first account created");
            (auth::with_local_session(jar, &st, &user, &hash), Redirect::to("/setup/instance")).into_response()
        }
        Err(e) => account(f.username, Some(told(&e))),
    }
}

/// Second step, behind sign-in like any other page.
pub async fn instance_page(_: ManagesInstances, State(st): State<AppState>) -> Response {
    match st.store.list() {
        Ok(list) if list.is_empty() => {
            render(SetupInstancePage { look: look(), form: InstanceFields::default(), error: None })
        }
        Ok(_) => Redirect::to("/").into_response(),
        Err(e) => server_error(e),
    }
}

pub async fn create_instance(_: ManagesInstances, State(st): State<AppState>, Form(f): Form<InstanceForm>) -> Response {
    match create_from(&st, &f) {
        Ok(_) => Redirect::to("/").into_response(),
        Err(e) => {
            let page = SetupInstancePage { look: look(), form: f.into_fields(None), error: Some(told(&e)) };
            (StatusCode::UNPROCESSABLE_ENTITY, render(page)).into_response()
        }
    }
}

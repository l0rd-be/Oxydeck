//! "Users" page, reserved to general admins: local accounts, OpenID Connect accounts that have already signed in, and their rights.
use anyhow::{Context, Result};
use axum::{
    Form,
    extract::{Path, State},
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::{Form as MultiForm, cookie::PrivateCookieJar};
use serde::Deserialize;

use super::{
    AppState,
    access::ManagesUsers,
    account, auth,
    downloads::answer,
    oidc,
    pages::{nav, server_error},
    render,
    views::{AccessFields, UserRow, UsersPage},
};
use crate::{
    authz::{Access, Action, Role},
    i18n::{msg, t},
    store::Account,
};

fn is_me(account: Account) -> bool {
    account::me().is_some_and(|m| m.account == Some(account))
}

pub async fn list(_: ManagesUsers, State(st): State<AppState>) -> Response {
    let lists = || anyhow::Ok((st.store.list()?, st.store.list_users()?, st.store.list_sso_users()?));
    let (instances, local, sso) = match lists() {
        Ok(l) => l,
        Err(e) => return server_error(e),
    };
    let fields = |access: &Access| AccessFields::new(access, &instances);
    let local = local.into_iter().map(|u| UserRow {
        id: u.id,
        is_local: true,
        is_me: is_me(Account::Local(u.id)),
        fields: fields(&u.access),
        name: String::new(),
        username: u.username,
        created_at: u.created_at,
        group: None,
    });
    let sso = sso.into_iter().map(|u| UserRow {
        id: u.id,
        is_local: false,
        is_me: is_me(Account::Sso(u.id)),
        fields: fields(&u.access),
        group: u.admin_group.clone().filter(|_| oidc::admin_by_group(&st, &u)),
        name: if u.name == u.username { String::new() } else { u.name },
        username: u.username,
        created_at: u.created_at,
    });
    render(UsersPage { nav: nav(&st, "users"), rows: local.chain(sso).collect(), fields: fields(&Access::default()) })
}

/// No role: Viewer. A general admin sees every instance: instances sent with that role are ignored.
fn access_from(role: Option<&str>, instances: Vec<i64>) -> Result<Access> {
    let role = role.map_or(Some(Role::default()), Role::parse).context(msg!("unknown role"))?;
    let instances = if role == Role::Admin { Default::default() } else { instances.into_iter().collect() };
    Ok(Access { role, instances })
}

#[derive(Deserialize)]
pub struct NewUser {
    username: String,
    password: String,
    role: Option<String>,
    #[serde(default)]
    instances: Vec<i64>,
}

pub async fn create(_: ManagesUsers, State(st): State<AppState>, MultiForm(f): MultiForm<NewUser>) -> Response {
    let run = async {
        let access = access_from(f.role.as_deref(), f.instances)?;
        let hash = auth::hash_new(f.password).await?;
        st.store.create_user(&f.username, &hash, &access)?;
        Ok(t!("Account added"))
    };
    answer(run.await)
}

#[derive(Deserialize)]
pub struct AccessForm {
    role: Option<String>,
    #[serde(default)]
    instances: Vec<i64>,
}

fn save_access(st: &AppState, account: Account, f: AccessForm) -> Response {
    let saved = access_from(f.role.as_deref(), f.instances).and_then(|access| {
        st.store.set_access(account, &access, st.cfg.has_env_account())?;
        tracing::info!(by = %account::me().unwrap_or_default().login, ?account, ?access, "rights changed");
        Ok(access)
    });
    match saved {
        // An admin who has just removed that role from themselves no longer has access to this page.
        Ok(access) if is_me(account) && !access.can(Action::ManageUsers) => Redirect::to("/").into_response(),
        saved => answer(saved.map(|_| t!("Access saved"))),
    }
}

pub async fn set_access(
    _: ManagesUsers,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    MultiForm(f): MultiForm<AccessForm>,
) -> Response {
    save_access(&st, Account::Local(id), f)
}

pub async fn set_sso_access(
    _: ManagesUsers,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    MultiForm(f): MultiForm<AccessForm>,
) -> Response {
    save_access(&st, Account::Sso(id), f)
}

#[derive(Deserialize)]
pub struct NewPassword {
    password: String,
}

/// Changing a password closes the account's sessions; we reopen that of the person changing their own.
pub async fn set_password(
    _: ManagesUsers,
    State(st): State<AppState>,
    jar: PrivateCookieJar,
    Path(id): Path<i64>,
    Form(f): Form<NewPassword>,
) -> Response {
    let result = async {
        let hash = auth::hash_new(f.password).await?;
        st.store.set_user_password(id, &hash)?;
        anyhow::Ok(hash)
    }
    .await;
    let done = t!("Password changed");
    match result {
        Ok(hash) if is_me(Account::Local(id)) => {
            let login = account::me().unwrap_or_default().login;
            (auth::with_local_session(jar, &st, &login, &hash), done).into_response()
        }
        result => answer(result.map(|_| done)),
    }
}

/// `prefs`: key of the account's preferences, which go with it.
fn delete_account(st: &AppState, account: Account, prefs: Result<Option<String>>) -> Response {
    if is_me(account) {
        return answer(Err(msg!("can't delete the account in use").into()));
    }
    let deleted = prefs.and_then(|prefs| {
        st.store.delete_account(account, st.cfg.has_env_account())?;
        prefs.map_or(Ok(()), |key| st.store.delete_setting(&key))
    });
    answer(deleted.map(|()| t!("Account deleted")))
}

pub async fn delete(_: ManagesUsers, State(st): State<AppState>, Path(id): Path<i64>) -> Response {
    let prefs =
        st.store.list_users().map(|l| l.into_iter().find(|u| u.id == id).map(|u| account::local_key(&u.username)));
    delete_account(&st, Account::Local(id), prefs)
}

/// The person can come back if the provider allows it: they then restart as Viewer, with no instance.
pub async fn delete_sso(_: ManagesUsers, State(st): State<AppState>, Path(id): Path<i64>) -> Response {
    let prefs =
        st.store.list_sso_users().map(|l| l.into_iter().find(|u| u.id == id).map(|u| account::sso_key(&u.subject)));
    delete_account(&st, Account::Sso(id), prefs)
}

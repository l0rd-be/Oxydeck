//! The dialogs of dialogs.js, through the real routes: the form comes without the page, the answer is a message.
use super::*;

fn in_dialog(mut req: Request<Body>) -> Request<Body> {
    req.headers_mut().insert("x-dialog", "1".parse().unwrap());
    req
}

#[tokio::test]
async fn an_instance_is_added_edited_and_deleted_in_a_dialog() {
    let (app, st) = app(true);
    let go = async |req: Request<Body>| {
        let r = app.clone().oneshot(req).await.unwrap();
        (r.status(), body(r).await)
    };
    // The "+" opens the dialog, with the empty form the page holds: there is no page to add an instance.
    let (_, list) = go(get_req("/instances")).await;
    assert!(list.contains("Aucune instance"), "{list}");
    let opener = r#"id="add-instance" data-dialog="instance-dialog" data-template="instance-new""#;
    assert!(list.contains(opener), "{list}");
    let f = list.split(r#"<template id="instance-new">"#).nth(1).unwrap().split("</template>").next().unwrap();
    assert_eq!(app.clone().oneshot(get_req("/instances/new")).await.unwrap().status(), StatusCode::NOT_FOUND);

    // The form: the software first, with the connection test.
    assert!(
        !f.contains("<html") && f.contains(r#"data-url="/instances""#) && f.contains(r#"hx-post="/instances/test""#),
        "{f}"
    );
    assert!(f.find(r#"name="kind""#).unwrap() < f.find(r#"name="name""#).unwrap());
    assert!(f.contains("data-error hidden") && f.contains(">Ajouter</button>"), "{f}");

    // An error is a message for the dialog, which stays open; nothing is saved.
    let bad = "kind=qbittorrent&name=q&base_url=http://127.0.0.1:9&username=u&secret=k&disk=beaucoup&disk_unit=t";
    let (status, text) = go(in_dialog(form("/instances", bad))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text.contains("pas une taille de disque") && !text.contains('<'), "{text}");
    assert!(st.store.list().unwrap().is_empty());

    // Success: a message, and the refreshed list holds the instance and its menu.
    let added =
        go(in_dialog(form("/instances", "kind=sabnzbd&name=nas&base_url=http://127.0.0.1:9&secret=k&enabled=on")));
    assert_eq!(added.await, (StatusCode::OK, "Instance ajoutée".into()));
    let id = st.store.list().unwrap()[0].id;
    let (_, list) = go(get_req("/instances")).await;
    for part in [
        format!(r#"id="act-i{id}" popovertarget="menu-i{id}" aria-label="Actions pour nas""#),
        format!(r#"href="/instances/{id}/edit" data-dialog="instance-dialog" data-src="/instances/{id}/edit""#),
        format!(r#"data-dialog="instance-remove-dialog" data-url="/instances/{id}/delete""#),
    ] {
        assert!(list.contains(&part), "{part}");
    }
    // The page of the instance edits it in the same dialog, and holds it.
    let (_, page) = go(get_req(&format!("/instances/{id}"))).await;
    for part in [
        format!(
            r#"id="edit-instance" title="Modifier" href="/instances/{id}/edit" data-dialog="instance-dialog" data-src="/instances/{id}/edit""#
        ),
        r#"<dialog class="modal" id="instance-dialog""#.to_string(),
    ] {
        assert!(page.contains(&part), "{part}");
    }

    // Editing: the form filled in, sent to the instance; an empty secret keeps the saved one.
    let (_, f) = go(in_dialog(get_req(&format!("/instances/{id}/edit")))).await;
    assert!(
        f.contains("Modifier nas")
            && f.contains(r#"value="nas""#)
            && f.contains(&format!(r#"data-url="/instances/{id}""#))
    );
    let saved = go(in_dialog(form(
        &format!("/instances/{id}"),
        "kind=sabnzbd&name=ygg2&base_url=http://127.0.0.1:9&enabled=on",
    )));
    assert_eq!(saved.await, (StatusCode::OK, "Instance enregistrée".into()));
    let inst = st.store.get(id).unwrap().unwrap();
    assert_eq!((inst.name.as_str(), inst.secret.as_str()), ("ygg2", "k"));

    let deleted = go(in_dialog(form(&format!("/instances/{id}/delete"), "")));
    assert_eq!(deleted.await, (StatusCode::OK, "Instance supprimée".into()));
    assert!(st.store.list().unwrap().is_empty());
}

/// The block shown in place of the instances, when there are none.
fn empty_screen(page: &str) -> &str {
    let from = page.find(r#"<section class="empty">"#).expect("an empty screen");
    &page[from..from + page[from..].find("</section>").unwrap()]
}

/// Without instances, the dashboard, the history and the instances show the same screen: a question mark,
/// and one button, the same everywhere, that opens the dialog to add one.
#[tokio::test]
async fn the_empty_pages_show_the_same_screen() {
    let (app, _) = app(true);
    let mut screens = Vec::new();
    for uri in ["/", "/history", "/instances"] {
        let page = body(app.clone().oneshot(get_req(uri)).await.unwrap()).await;
        let screen = empty_screen(&page);
        assert!(screen.contains("#question-mark\"") && !page.contains("#tap\""), "{uri} : {screen}");
        assert!(screen.contains(r#"data-dialog="instance-dialog" data-template="instance-new""#), "{uri}");
        assert_eq!(page.matches(r#"id="add-instance""#).count(), 1, "{uri}");
        screens.push(screen.to_string());
        let form = page.split(r#"<template id="instance-new">"#).nth(1).unwrap_or_default().trim_start();
        assert!(form.starts_with(r#"<form class="form" id="instance-form""#), "{uri}");
        assert!(!page.contains("/instances/new"), "{uri}");
    }
    assert!(screens[0] == screens[1] && screens[1] == screens[2], "{screens:#?}");
}

/// Accounts use the same dialogs: opened by `data-dialog`, ended by the shared Cancel and action.
#[tokio::test]
async fn accounts_use_the_same_dialogs() {
    let (app, _) = app(true);
    let page = body(app.clone().oneshot(get_req("/users")).await.unwrap()).await;
    assert!(page.contains(r#"id="add-user" data-dialog="user-dialog" data-url="/users""#), "{page}");
    assert!(!page.contains("data-account"));
    assert_eq!(page.matches("data-close").count(), 4);
    let r = app
        .oneshot(in_dialog(form("/users", "username=ana&password=correct-horse-battery&role=viewer")))
        .await
        .unwrap();
    assert_eq!((r.status(), body(r).await), (StatusCode::OK, "Compte ajouté".into()));
}

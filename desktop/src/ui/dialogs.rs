use super::look::{COLORS, FONTS, SIZES, THEMES, full_date, visible_color};
use super::{Dialog, State, away};
use dioxus::prelude::*;
use frictionfree_diary::api::Version;
use frictionfree_diary::model::{Notebook, now};
use frictionfree_diary::worker::Status;

/// Shown until there is a diary on this PC.
#[component]
pub fn Welcome(status: Status) -> Element {
    rsx! {
        div { class: "blank whole",
            div { class: "notice",
                h1 { "FrictionFree Diary" }
                if status.address.is_none() {
                    p { "Connect to your diary server to bring your diary to this PC. It is the same server your phone syncs with." }
                    ConnectForm {}
                } else if status.waiting {
                    p { "Connected. Your phone hasn't sent its diary to the server yet." }
                    p { "On your phone, open Settings > Claude Access in the connected edition. Your entries will appear here by themselves." }
                } else if let Some(problem) = status.problem.filter(|_| !status.running) {
                    p { class: "problem", role: "alert", "{problem}" }
                } else {
                    p { role: "status", "Bringing your diary to this PC…" }
                }
            }
        }
    }
}

#[component]
fn ConnectForm() -> Element {
    let mut state = use_context::<State>();
    let mut address = use_signal(String::new);
    let mut key = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut problem = use_signal(|| None::<String>);
    let connect = move |event: FormEvent| async move {
        event.prevent_default();
        if busy() {
            return;
        }
        busy.set(true);
        problem.set(None);
        let worker = state.worker.read().clone();
        let (to, with) = (address(), key());
        match away(move || worker.connect(&to, &with)).await {
            Some(Ok(())) => {
                key.set(String::new());
                state.dialog.set(None);
            }
            Some(Err(message)) => problem.set(Some(message)),
            None => problem.set(Some("Connecting didn't finish. Try again.".into())),
        }
        busy.set(false);
    };
    rsx! {
        form { class: "form", onsubmit: connect,
            label { "Server address"
                input {
                    placeholder: "https://…workers.dev",
                    autocomplete: "off",
                    spellcheck: "false",
                    oninput: move |event| address.set(event.value()),
                    onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                }
            }
            label { "Owner key"
                input { r#type: "password", autocomplete: "off", oninput: move |event| key.set(event.value()) }
                small { "Used once to connect. It isn't saved on this PC." }
            }
            if let Some(problem) = problem() {
                p { class: "problem", role: "alert", "{problem}" }
            }
            button { class: "primary", r#type: "submit", disabled: busy(), if busy() { "Connecting…" } else { "Connect" } }
        }
    }
}

#[component]
pub fn Dialogs() -> Element {
    let mut state = use_context::<State>();
    let Some(dialog) = state.dialog.read().clone() else { return rsx! {} };
    let title = match &dialog {
        Dialog::Connect => "Connect this PC",
        Dialog::Settings => "Settings",
        Dialog::Notebook(None) => "New notebook",
        Dialog::Notebook(Some(_)) => "Edit notebook",
        Dialog::Delete => "Delete this entry?",
        Dialog::Versions => "Earlier versions",
    };
    rsx! {
        div { class: "shade", onclick: move |_| state.dialog.set(None),
            div { class: "dialog", role: "dialog", "aria-modal": "true", "aria-label": title, onclick: move |event| event.stop_propagation(),
                h1 { "{title}" }
                match dialog {
                    Dialog::Connect => rsx! {
                        p { "Use the server address and owner key that your phone is connected with." }
                        ConnectForm {}
                    },
                    Dialog::Settings => rsx! { Settings {} },
                    Dialog::Notebook(notebook) => rsx! { NotebookForm { notebook } },
                    Dialog::Delete => rsx! {
                        p { "It will also be deleted from your phone and the online copy." }
                        div { class: "actions",
                            button { onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                                onclick: move |_| state.dialog.set(None), "Keep it"
                            }
                            button { class: "danger", onclick: move |_| { state.dialog.set(None); state.delete_open(); }, "Delete" }
                        }
                    },
                    Dialog::Versions => rsx! { Versions {} },
                }
            }
        }
    }
}

#[component]
fn Settings() -> Element {
    let mut state = use_context::<State>();
    let look = state.look.read().clone();
    let status = state.status.read().clone();
    let save = move || {
        let store = state.store.read().clone();
        state.check(state.look.read().save(&store));
    };
    rsx! {
        div { class: "form",
            label { "Theme"
                select { onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                    onchange: move |event| { state.look.write().theme = event.value(); save(); },
                    for (id , name) in THEMES { option { key: "{id}", value: id, selected: look.theme == id, "{name}" } }
                }
            }
            label { "Font"
                select { onchange: move |event| { state.look.write().font = event.value(); save(); },
                    for (id , name) in FONTS { option { key: "{id}", value: id, selected: look.font == id, "{name}" } }
                }
            }
            label { "Text size"
                select { onchange: move |event| { state.look.write().size = event.value(); save(); },
                    for (id , name) in SIZES { option { key: "{id}", value: id, selected: look.size == id, "{name}" } }
                }
            }
        }
        h2 { "Sync" }
        if let Some(address) = status.address {
            p { "This PC syncs with {address}." }
            p { "If you disconnect, the diary stays on this PC but stops syncing." }
            div { class: "actions",
                button { onclick: move |_| {
                        if let Err(problem) = state.worker.read().disconnect() {
                            state.problem.set(Some(problem));
                        }
                    }, "Disconnect"
                }
                button { class: "primary", onclick: move |_| state.dialog.set(None), "Done" }
            }
        } else {
            p { "This PC isn't connected." }
            div { class: "actions",
                button { onclick: move |_| state.dialog.set(Some(Dialog::Connect)), "Connect" }
                button { class: "primary", onclick: move |_| state.dialog.set(None), "Done" }
            }
        }
    }
}

#[component]
fn NotebookForm(notebook: Option<Notebook>) -> Element {
    let mut state = use_context::<State>();
    let start = notebook.unwrap_or_else(|| Notebook {
        id: uuid::Uuid::new_v4().to_string(),
        icon: "book".into(),
        color_hex: COLORS[1].0.into(),
        created_at: now(),
        ..Default::default()
    });
    // The text boxes keep their own text, because writing it back while someone types quickly loses letters.
    let first = use_hook(|| start.clone());
    let mut draft = use_signal(|| start);
    let save = move |event: FormEvent| {
        event.prevent_default();
        let mut notebook = draft();
        notebook.name = notebook.name.trim().into();
        if notebook.name.is_empty() {
            return;
        }
        let store = state.store.read().clone();
        if state.check(store.save_notebook(&notebook)).is_some() {
            state.reload();
            state.worker.read().changed();
            state.dialog.set(None);
        }
    };
    rsx! {
        form { class: "form", onsubmit: save,
            label { "Name"
                input {
                    initial_value: "{first.name}",
                    autocomplete: "off",
                    oninput: move |event| draft.write().name = event.value(),
                    onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                }
            }
            label { "Description"
                input { initial_value: "{first.description}", autocomplete: "off", oninput: move |event| draft.write().description = event.value() }
            }
            div { class: "colors", role: "group", "aria-label": "Color",
                for (hex , name) in COLORS.into_iter().skip(1) {
                    button {
                        key: "{hex}",
                        r#type: "button",
                        title: name,
                        "aria-label": name,
                        "aria-pressed": draft.read().color_hex.eq_ignore_ascii_case(hex),
                        style: "--color: {visible_color(hex).unwrap_or_default()}",
                        onclick: move |_| draft.write().color_hex = hex.into(),
                    }
                }
            }
            div { class: "actions",
                button { r#type: "button", onclick: move |_| state.dialog.set(None), "Cancel" }
                button { class: "primary", r#type: "submit", disabled: draft.read().name.trim().is_empty(), "Save" }
            }
        }
    }
}

#[component]
fn Versions() -> Element {
    let mut state = use_context::<State>();
    let versions = use_resource(move || async move {
        let worker = state.worker.peek().clone();
        let id = state.open.peek().as_ref().map(|open| open.entry.id.clone())?;
        away(move || worker.versions(&id)).await
    });
    let mut restore = move |version: Version| {
        let Some(open) = state.open.read().clone() else { return };
        let store = state.store.read().clone();
        if let Some(entry) = state.check(store.save_text(&open.entry, &version.title, &version.content)) {
            state.saved(entry);
            if let Some(open) = state.open.write().as_mut() {
                open.fill += 1;
            }
            state.dialog.set(None);
        }
    };
    let list = versions.read().clone();
    rsx! {
        match list {
            None => rsx! { p { role: "status", "Getting them from the server…" } },
            Some(None) => rsx! { p { class: "problem", "They couldn't be loaded. Try again." } },
            Some(Some(Err(problem))) => rsx! { p { class: "problem", role: "alert", "{problem}" } },
            Some(Some(Ok(versions))) if versions.is_empty() => rsx! { p { "This entry has no earlier versions." } },
            Some(Some(Ok(versions))) => rsx! {
                p { "If you restore one, the current text is kept here too." }
                div { class: "versions",
                    for (i , version) in versions.into_iter().enumerate() {
                        div { key: "{i}",
                            p { class: "when",
                                if version.edited_by == "claude" { "Written by Claude, " } else { "Written by you, " }
                                "replaced {full_date(version.saved_at)}"
                            }
                            if !version.title.is_empty() {
                                strong { "{version.title}" }
                            }
                            pre { "{version.content}" }
                            button { onclick: move |_| restore(version.clone()), "Restore" }
                        }
                    }
                }
            },
        }
        div { class: "actions",
            button { onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                onclick: move |_| state.dialog.set(None), "Close"
            }
        }
    }
}

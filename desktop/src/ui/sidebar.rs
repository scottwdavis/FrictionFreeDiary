use super::look::{Icon, clock, day_of, visible_color};
use super::{Dialog, State, View};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use dioxus::prelude::*;
use std::collections::{HashMap, HashSet};

#[component]
pub fn Sidebar() -> Element {
    let mut state = use_context::<State>();
    let mut every_tag = use_signal(|| false);
    let entries = state.entries.read();
    let mut in_notebook: HashMap<&str, usize> = HashMap::new();
    let mut tagged: HashMap<&str, usize> = HashMap::new();
    let (mut current, mut favorites, mut archived) = (0, 0, 0);
    for entry in entries.iter() {
        if entry.is_archived {
            archived += 1;
            continue;
        }
        current += 1;
        favorites += usize::from(entry.is_favorite);
        *in_notebook.entry(&entry.notebook_id).or_default() += 1;
        entry.tags.iter().for_each(|tag| *tagged.entry(tag).or_default() += 1);
    }
    let mut tags: Vec<_> = tagged.into_iter().collect();
    tags.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let hidden_tags = tags.len().saturating_sub(12);
    if !every_tag() {
        tags.truncate(12);
    }
    let view = state.view.read().clone();

    rsx! {
        nav { class: "sidebar",
            button { class: "primary new", title: "Ctrl+N", onclick: move |_| state.new_entry(),
                Icon { name: "plus" }
                "New entry"
            }
            div { class: "scroll",
                Choice { label: "All entries", count: current, view: View::All, icon: "all" }
                Choice { label: "Favorites", count: favorites, view: View::Favorites, icon: "heart" }
                Choice { label: "Archived", count: archived, view: View::Archived, icon: "archive" }

                Calendar {}

                div { class: "section",
                    h2 { "Notebooks" }
                    button { class: "quiet", title: "New notebook", "aria-label": "New notebook",
                        onclick: move |_| state.dialog.set(Some(Dialog::Notebook(None))),
                        Icon { name: "plus" }
                    }
                }
                for notebook in state.notebooks.read().iter().cloned() {
                    div { class: "notebook", key: "{notebook.id}",
                        Choice {
                            label: notebook.name.clone(),
                            count: in_notebook.get(notebook.id.as_str()).copied().unwrap_or(0),
                            view: View::Notebook(notebook.id.clone()),
                            color: visible_color(&notebook.color_hex).unwrap_or("currentColor".into()),
                        }
                        button { class: "quiet", title: "Edit notebook", "aria-label": "Edit {notebook.name}",
                            onclick: move |_| state.dialog.set(Some(Dialog::Notebook(Some(notebook.clone())))),
                            Icon { name: "edit" }
                        }
                    }
                }

                if !tags.is_empty() {
                    div { class: "section", h2 { "Tags" } }
                    div { class: "tags",
                        for (tag , count) in tags {
                            button {
                                key: "{tag}",
                                class: "tag",
                                title: "{count} entries",
                                "aria-pressed": view == View::Tag(tag.into()),
                                onclick: {
                                    let tag = tag.to_string();
                                    move |_| state.view.set(View::Tag(tag.clone()))
                                },
                                "#{tag}"
                            }
                        }
                        if hidden_tags > 0 {
                            button { class: "link", onclick: move |_| every_tag.toggle(),
                                if every_tag() { "Show fewer" } else { "Show {hidden_tags} more" }
                            }
                        }
                    }
                }
            }
            SyncLine {}
        }
    }
}

#[component]
fn Choice(label: String, count: usize, view: View, icon: Option<&'static str>, color: Option<String>) -> Element {
    let mut state = use_context::<State>();
    let current = *state.view.read() == view;
    rsx! {
        button { class: "choice", "aria-current": current, onclick: move |_| state.view.set(view.clone()),
            if let Some(name) = icon {
                Icon { name }
            }
            if let Some(color) = color {
                span { class: "dot", style: "background: {color}" }
            }
            span { class: "label", "{label}" }
            span { class: "count", "{count}" }
        }
    }
}

#[component]
fn SyncLine() -> Element {
    let mut state = use_context::<State>();
    let status = state.status.read().clone();
    let text = if status.address.is_none() {
        "Not connected".to_string()
    } else if status.running {
        "Syncing…".into()
    } else if status.waiting {
        "Waiting for your phone to sync".into()
    } else {
        match status.last_sync {
            Some(time) if day_of(time) == Local::now().date_naive() => format!("Synced at {}", clock(time)),
            Some(time) => format!("Synced on {}", day_of(time).format("%B %-d")),
            None => "Not synced yet".into(),
        }
    };
    rsx! {
        footer {
            if let Some(problem) = &status.problem {
                p { class: "problem", role: "status", "{problem}" }
            }
            div { class: "syncline",
                if status.address.is_none() {
                    button { class: "link", onclick: move |_| state.dialog.set(Some(Dialog::Connect)), "Connect to sync" }
                } else {
                    button { class: "link", title: "Sync now", onclick: move |_| state.worker.read().sync_now(), "{text}" }
                }
                button { class: "quiet", title: "Settings", "aria-label": "Settings",
                    onclick: move |_| state.dialog.set(Some(Dialog::Settings)),
                    Icon { name: "settings" }
                }
            }
        }
    }
}

#[component]
fn Calendar() -> Element {
    let mut state = use_context::<State>();
    let today = Local::now().date_naive();
    let mut month = use_signal(|| today.with_day(1).unwrap());
    let written = use_memo(move || {
        state.entries.read().iter().filter(|entry| !entry.is_archived).map(|entry| day_of(entry.created_at)).collect::<HashSet<NaiveDate>>()
    });
    let first = month();
    let start = first - Days::new(first.weekday().num_days_from_monday().into());
    let days: Vec<NaiveDate> = start.iter_days().take_while(|day| *day < first || day.month() == first.month() || day.weekday().num_days_from_monday() != 0).collect();
    let picked = match &*state.view.read() {
        View::Day(day) => Some(*day),
        _ => None,
    };
    let mut go = move |months: i32| {
        let to = if months < 0 { first.checked_sub_months(Months::new(-months as u32)) } else { first.checked_add_months(Months::new(months as u32)) };
        month.set(to.unwrap_or(first));
    };
    rsx! {
        div { class: "calendar",
            div { class: "month",
                button { class: "quiet", title: "Previous month (Shift: year)", "aria-label": "Previous month",
                    onclick: move |event| go(if event.modifiers().shift() { -12 } else { -1 }),
                    Icon { name: "left" }
                }
                button { class: "quiet name", title: "Go to this month", onclick: move |_| month.set(today.with_day(1).unwrap()),
                    {first.format("%B %Y").to_string()}
                }
                button { class: "quiet", title: "Next month (Shift: year)", "aria-label": "Next month",
                    onclick: move |event| go(if event.modifiers().shift() { 12 } else { 1 }),
                    Icon { name: "right" }
                }
            }
            div { class: "days",
                for name in ["M", "T", "W", "T", "F", "S", "S"] {
                    span { class: "weekday", "aria-hidden": "true", "{name}" }
                }
                for day in days {
                    button {
                        key: "{day}",
                        class: "day",
                        class: if day.month() != first.month() { "outside" },
                        class: if day == today { "today" },
                        class: if written.read().contains(&day) { "written" },
                        "aria-pressed": picked == Some(day),
                        "aria-label": day.format("%A, %B %-d").to_string(),
                        onclick: move |_| state.view.set(if picked == Some(day) { View::All } else { View::Day(day) }),
                        "{day.day()}"
                    }
                }
            }
        }
    }
}

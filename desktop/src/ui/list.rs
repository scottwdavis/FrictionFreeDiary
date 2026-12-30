use super::look::{Icon, clock, day_of, visible_color};
use super::{State, View};
use chrono::Datelike;
use dioxus::prelude::*;
use frictionfree_diary::markdown::preview;
use frictionfree_diary::model::Entry;
use std::rc::Rc;

const PAGE: usize = 60;

fn matches(entry: &Entry, view: &View, words: &str) -> bool {
    let in_view = match view {
        View::Archived => entry.is_archived,
        _ if entry.is_archived => false,
        View::All => true,
        View::Favorites => entry.is_favorite,
        View::Notebook(id) => entry.notebook_id == *id,
        View::Tag(tag) => entry.tags.contains(tag),
        View::Day(day) => day_of(entry.created_at) == *day,
    };
    in_view
        && (words.is_empty()
            || entry.title.to_lowercase().contains(words)
            || entry.content.to_lowercase().contains(words)
            || entry.tags.iter().any(|tag| tag.contains(words)))
}

#[component]
pub fn List() -> Element {
    let mut state = use_context::<State>();
    let mut shown = use_signal(|| PAGE);
    let view = state.view.read().clone();
    let query = state.query.read().clone();
    // A different list starts at its top.
    let which = use_memo(move || (state.view.read().clone(), state.query.read().clone()));
    use_effect(move || {
        which.read();
        shown.set(PAGE);
        document::eval("document.getElementById('entries')?.scrollTo(0, 0)");
    });

    let words = query.trim().to_lowercase();
    let mut found: Vec<Rc<Entry>> = state.entries.read().iter().filter(|entry| matches(entry, &view, &words)).cloned().collect();
    let total = found.len();
    // Stable, so both parts stay newest first.
    found.sort_by_key(|entry| !entry.is_pinned);
    found.truncate(shown());

    let title = match &view {
        View::All => "All entries".to_string(),
        View::Favorites => "Favorites".into(),
        View::Archived => "Archived".into(),
        View::Tag(tag) => format!("#{tag}"),
        View::Day(day) => day.format("%B %-d, %Y").to_string(),
        View::Notebook(id) => state.notebooks.read().iter().find(|notebook| notebook.id == *id).map_or("Notebook".into(), |notebook| notebook.name.clone()),
    };
    let current = state.open.read().as_ref().map(|open| open.entry.id.clone());

    let mut rows = Vec::new();
    let mut month = None;
    let mut last_day = None;
    for entry in found {
        let day = day_of(entry.created_at);
        let heading = if entry.is_pinned { None } else { Some((day.year(), day.month())) };
        let new_heading = (rows.is_empty() || heading != month).then(|| match heading {
            None => "Pinned".to_string(),
            Some(_) => day.format("%B %Y").to_string(),
        });
        let new_day = new_heading.is_some() || entry.is_pinned || last_day != Some(day);
        month = heading;
        last_day = Some(day);
        rows.push((new_heading, new_day, entry));
    }

    rsx! {
        section { class: "list", "aria-label": "Entries",
            header {
                label { class: "search",
                    Icon { name: "search" }
                    input {
                        id: "search",
                        r#type: "search",
                        placeholder: "Search",
                        "aria-label": "Search entries",
                        autocomplete: "off",
                        oninput: move |event| state.query.set(event.value()),
                    }
                }
                h1 { "{title}" }
                span { class: "count", if total == 1 { "1 entry" } else { "{total} entries" } }
            }
            div {
                id: "entries",
                class: "scroll",
                onscroll: move |event| {
                    let left = f64::from(event.scroll_height()) - event.scroll_top() - f64::from(event.client_height());
                    if left < 1200.0 && shown() < total {
                        shown += PAGE;
                    }
                },
                for (heading , new_day , entry) in rows {
                    Fragment { key: "{entry.id}",
                        if let Some(heading) = heading {
                            h2 { "{heading}" }
                        }
                        Card { current: current.as_ref() == Some(&entry.id), new_day, entry }
                    }
                }
                if total == 0 {
                    p { class: "none",
                        if !words.is_empty() { "Nothing here matches “{query}”." } else { "No entries here yet. Press Ctrl+N to write one." }
                    }
                }
            }
        }
    }
}

#[component]
fn Card(entry: Rc<Entry>, current: bool, new_day: bool) -> Element {
    let state = use_context::<State>();
    let day = day_of(entry.created_at);
    let color = visible_color(&entry.color_hex).unwrap_or("transparent".into());
    let text = preview(&entry.content, 160);
    let label = if entry.is_pinned { day.format("%b %-d, %Y").to_string() } else { clock(entry.created_at) };
    rsx! {
        button {
            class: "card",
            "aria-current": current,
            style: "--color: {color}",
            onclick: {
                let entry = entry.clone();
                move |_| state.show(&entry)
            },
            span { class: "leaf",
                if new_day {
                    b { "{day.day()}" }
                    small { {day.format("%a").to_string()} }
                }
            }
            span { class: "about",
                if !entry.title.trim().is_empty() {
                    strong { "{entry.title}" }
                }
                if !text.is_empty() {
                    span { class: "preview", "{text}" }
                }
                span { class: "meta",
                    span { "{label}" }
                    if entry.is_favorite { Icon { name: "heart" } }
                    if entry.photo_count > 0 {
                        Icon { name: "photo" }
                        span { "{entry.photo_count}" }
                    }
                    if let Some(place) = &entry.location_name {
                        span { class: "place", "{place}" }
                    }
                }
            }
        }
    }
}

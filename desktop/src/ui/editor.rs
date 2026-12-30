use super::look::{COLORS, Icon, full_date, local, visible_color};
use super::{Dialog, State, View};
use chrono::{Local, NaiveDateTime, TimeZone};
use dioxus::prelude::*;
use frictionfree_diary::markdown::{Block, Span, parse};
use frictionfree_diary::model::Entry;

const TOOLS: [(&str, &str, &str); 8] = [
    ("bold", "B", "Bold (Ctrl+B)"),
    ("italic", "I", "Italic (Ctrl+I)"),
    ("heading", "H", "Heading"),
    ("list", "•", "List"),
    ("task", "☐", "Checklist"),
    ("quote", "❝", "Quote"),
    ("code", "‹›", "Code"),
    ("time", "Now", "Insert the time"),
];

#[component]
pub fn Pane() -> Element {
    let mut state = use_context::<State>();
    let Some(open) = state.open.read().clone() else {
        return rsx! {
            main { class: "pane blank",
                div { class: "notice",
                    p { "Pick an entry to read it, or start a new one." }
                    button { class: "primary", onclick: move |_| state.new_entry(), "New entry" }
                }
            }
        };
    };
    let entry = open.entry.clone();
    let state_of = state.store.read().state::<Entry>(&entry.id).ok().flatten();
    let by_claude = state_of.as_ref().is_some_and(|sync| sync.last_edited_by == "claude");
    let has_history = state_of.is_some_and(|sync| sync.has_history);
    let unknown = !state.notebooks.read().iter().any(|notebook| notebook.id == entry.notebook_id);

    rsx! {
        main { class: "pane",
            header {
                select {
                    "aria-label": "Notebook",
                    onchange: move |event| state.change(|entry| entry.notebook_id = event.value()),
                    if unknown {
                        option { value: "{entry.notebook_id}", selected: true, "No notebook" }
                    }
                    for notebook in state.notebooks.read().iter() {
                        option { key: "{notebook.id}", value: "{notebook.id}", selected: notebook.id == entry.notebook_id, "{notebook.name}" }
                    }
                }
                Colors { color: entry.color_hex.clone() }
                span { class: "gap" }
                Toggle { icon: "heart", label: "Favorite", on: entry.is_favorite, onclick: move |_| state.change(|entry| entry.is_favorite ^= true) }
                Toggle { icon: "pin", label: "Pin", on: entry.is_pinned, onclick: move |_| state.change(|entry| entry.is_pinned ^= true) }
                Toggle { icon: "archive", label: "Archive", on: entry.is_archived, onclick: move |_| state.change(|entry| entry.is_archived ^= true) }
                if has_history {
                    button { class: "quiet", title: "Earlier versions", "aria-label": "Earlier versions",
                        onclick: move |_| state.dialog.set(Some(Dialog::Versions)),
                        Icon { name: "history" }
                    }
                }
                if open.saved {
                    button { class: "quiet", title: "Delete", "aria-label": "Delete",
                        onclick: move |_| state.dialog.set(Some(Dialog::Delete)),
                        Icon { name: "trash" }
                    }
                }
                if open.editing {
                    button { class: "primary", title: "Esc", onclick: move |_| state.stop_editing(), "Done" }
                } else {
                    button { class: "primary", title: "Ctrl+E", onclick: move |_| state.edit(), "Edit" }
                }
            }
            if open.editing {
                Editor { key: "{entry.id}-{open.fill}", entry: entry.clone(), is_new: !open.saved }
            } else {
                Reader { key: "{entry.id}", entry: entry.clone(), by_claude }
            }
        }
    }
}

#[component]
fn Toggle(icon: &'static str, label: &'static str, on: bool, onclick: EventHandler<MouseEvent>) -> Element {
    rsx! {
        button { class: "quiet toggle", title: label, "aria-label": label, "aria-pressed": on, onclick: move |event| onclick.call(event),
            Icon { name: icon }
        }
    }
}

#[component]
fn Colors(color: String) -> Element {
    let state = use_context::<State>();
    rsx! {
        div { class: "colors", role: "group", "aria-label": "Color",
            for (hex , name) in COLORS {
                button {
                    key: "{hex}",
                    title: name,
                    "aria-label": name,
                    "aria-pressed": color.eq_ignore_ascii_case(hex),
                    style: "--color: {visible_color(hex).unwrap_or_default()}",
                    onclick: move |_| state.change(|entry| entry.color_hex = hex.into()),
                }
            }
        }
    }
}

/// The text boxes keep their own text, so that saving never moves the cursor. A new key fills them again.
#[component]
fn Editor(entry: Entry, is_new: bool) -> Element {
    let state = use_context::<State>();
    let first = use_hook(|| (entry.title.clone(), entry.content.clone(), is_new));
    rsx! {
        div { class: "editor",
            input {
                id: "title",
                class: "title",
                placeholder: "Title",
                "aria-label": "Title",
                autocomplete: "off",
                spellcheck: "true",
                initial_value: "{first.0}",
                oninput: move |event| state.save_text(Some(event.value()), None),
            }
            input {
                r#type: "datetime-local",
                "aria-label": "Date and time",
                value: local(entry.created_at).format("%Y-%m-%dT%H:%M").to_string(),
                onchange: move |event| {
                    let typed = NaiveDateTime::parse_from_str(&event.value(), "%Y-%m-%dT%H:%M").ok();
                    if let Some(time) = typed.and_then(|time| Local.from_local_datetime(&time).earliest()) {
                        state.change(|entry| entry.created_at = time.timestamp_millis());
                    }
                },
            }
            div { class: "tools", role: "toolbar", "aria-label": "Formatting",
                for (kind , sign , label) in TOOLS {
                    button {
                        key: "{kind}",
                        class: "quiet {kind}",
                        title: label,
                        "aria-label": label,
                        // Keeps the selection in the text box.
                        onmousedown: move |event| event.prevent_default(),
                        onclick: move |_| { document::eval(&format!("diaryFormat('{kind}')")); },
                        "{sign}"
                    }
                }
            }
            textarea {
                id: "body",
                placeholder: "Write. Use #hashtags to tag an entry.",
                "aria-label": "Entry",
                spellcheck: "true",
                initial_value: "{first.1}",
                oninput: move |event| state.save_text(None, Some(event.value())),
                onmounted: move |event| async move { let _ = event.set_focus(true).await; },
            }
        }
    }
}

#[component]
fn Reader(entry: Entry, by_claude: bool) -> Element {
    let state = use_context::<State>();
    let photos = match entry.photo_count {
        0 => None,
        1 => Some("1 photo on your phone".to_string()),
        count => Some(format!("{count} photos on your phone")),
    };
    let in_text = frictionfree_diary::tags::extract_hashtags(&entry.text());
    let other_tags: Vec<_> = entry.tags.iter().filter(|tag| !in_text.contains(tag)).cloned().collect();
    rsx! {
        article { class: "scroll", ondoubleclick: move |_| state.edit(),
            if !entry.title.trim().is_empty() {
                h1 { "{entry.title}" }
            }
            p { class: "when", "{full_date(entry.created_at)}" }
            if photos.is_some() || entry.location_name.is_some() || by_claude {
                p { class: "facts",
                    if let Some(place) = &entry.location_name {
                        span { Icon { name: "place" } "{place}" }
                    }
                    if let Some(photos) = photos {
                        span { Icon { name: "photo" } "{photos}" }
                    }
                    if by_claude {
                        span { Icon { name: "edit" } "Last edited by Claude" }
                    }
                }
            }
            div { class: "text",
                for (i , block) in parse(&entry.content).into_iter().enumerate() {
                    BlockView { key: "{i}", block }
                }
            }
            if !other_tags.is_empty() {
                p { class: "facts",
                    for tag in other_tags {
                        TagLink { key: "{tag}", tag }
                    }
                }
            }
        }
    }
}

#[component]
fn BlockView(block: Block) -> Element {
    match block {
        Block::Heading(level, spans) => rsx! { h2 { class: "h{level}", Spans { spans } } },
        Block::Line(spans) => rsx! { p { Spans { spans } } },
        Block::Bullet(spans) => rsx! { p { class: "item", span { class: "mark", "•" } span { Spans { spans } } } },
        Block::Numbered(number, spans) => rsx! { p { class: "item", span { class: "mark", "{number}" } span { Spans { spans } } } },
        Block::Task(done, spans) => rsx! {
            p { class: "item", class: if done { "done" },
                span { class: "box", role: "img", "aria-label": if done { "Done" } else { "Not done" }, if done { Icon { name: "check" } } }
                span { Spans { spans } }
            }
        },
        Block::Quote(lines) => rsx! {
            blockquote {
                for (i , spans) in lines.into_iter().enumerate() {
                    p { key: "{i}", Spans { spans } }
                }
            }
        },
        Block::Code(code) => rsx! { pre { "{code}" } },
        Block::Rule => rsx! { hr {} },
        Block::Gap => rsx! { div { class: "space" } },
    }
}

#[component]
fn Spans(spans: Vec<Span>) -> Element {
    rsx! {
        for (i , span) in spans.into_iter().enumerate() {
            Fragment { key: "{i}",
                {match span {
                    Span::Text(text) => rsx! { "{text}" },
                    Span::Bold(spans) => rsx! { strong { Spans { spans } } },
                    Span::Italic(spans) => rsx! { em { Spans { spans } } },
                    Span::Strike(spans) => rsx! { s { Spans { spans } } },
                    Span::Code(code) => rsx! { code { "{code}" } },
                    // Opens in the browser.
                    Span::Link { label, url } => rsx! { a { href: "{url}", title: "{url}", "{label}" } },
                    Span::Image(alt) => rsx! { span { class: "image", Icon { name: "photo" } if alt.is_empty() { "Image" } else { "{alt}" } } },
                    Span::Tag(tag) => rsx! { TagLink { tag } },
                }}
            }
        }
    }
}

#[component]
fn TagLink(tag: String) -> Element {
    let mut state = use_context::<State>();
    rsx! {
        button { class: "link", ondoubleclick: move |event| event.stop_propagation(),
            onclick: {
                let tag = tag.to_lowercase();
                move |_| state.view.set(View::Tag(tag.clone()))
            },
            "#{tag}"
        }
    }
}

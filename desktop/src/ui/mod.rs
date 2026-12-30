mod dialogs;
mod editor;
mod list;
mod look;
mod sidebar;

use dioxus::desktop::tao::event::{Event as TaoEvent, WindowEvent};
use dioxus::desktop::tao::window::Icon as WindowIcon;
use dioxus::desktop::{Config, LogicalSize, WindowBuilder, WindowCloseBehaviour, use_wry_event_handler};
use dioxus::prelude::*;
use frictionfree_diary::model::{Entry, Notebook};
use frictionfree_diary::store::Store;
use frictionfree_diary::vault::{self, Opened};
use frictionfree_diary::worker::{self, Event, Handle, Status};
use futures_channel::mpsc::{UnboundedReceiver, unbounded};
use futures_util::StreamExt;
use futures_util::future::select;
use look::Look;
use std::pin::pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STYLE: &str = include_str!("style.css");
const SCRIPT: &str = include_str!("script.js");

/// What the window needs from the rest of the app.
#[derive(Clone)]
struct Backend {
    opened: Arc<Opened>,
    worker: Handle,
    events: Arc<Mutex<Option<UnboundedReceiver<Event>>>>,
}

pub fn launch() {
    let folder = vault::folder();
    let backend: Result<Backend, String> = vault::open(&folder).map(|opened| {
        let (send, events) = unbounded();
        let worker = worker::start(opened.store.clone(), move |event| drop(send.unbounded_send(event)));
        Backend { opened: Arc::new(opened), worker, events: Arc::new(Mutex::new(Some(events))) }
    });
    let window = WindowBuilder::new()
        .with_title("FrictionFree Diary")
        .with_inner_size(LogicalSize::new(1240.0, 800.0))
        .with_min_inner_size(LogicalSize::new(820.0, 520.0));
    let config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_icon(icon())
        .with_data_directory(folder.join("window"))
        // The right-click menu holds the spelling suggestions. The script limits it to text boxes.
        .with_disable_context_menu(false)
        // Hidden first, so that the last changes can still be sent.
        .with_close_behaviour(WindowCloseBehaviour::WindowHides)
        .with_custom_head(format!("<style>{STYLE}</style><script>{SCRIPT}</script>"));
    LaunchBuilder::desktop().with_cfg(config).with_context(backend).launch(Root);
}

fn icon() -> WindowIcon {
    dioxus::desktop::icon_from_memory(include_bytes!("../../assets/icon.png")).expect("the icon is a valid picture")
}

#[component]
fn Root() -> Element {
    match use_context::<Result<Backend, String>>() {
        Ok(backend) => rsx! { Diary { backend } },
        Err(problem) => {
            use_wry_event_handler(|event, _| {
                if matches!(event, TaoEvent::WindowEvent { event: WindowEvent::CloseRequested, .. }) {
                    std::process::exit(1);
                }
            });
            rsx! {
                div { class: "app blank", "data-theme": "windows",
                    div { class: "notice",
                        h1 { "Your diary didn't open" }
                        p { "{problem}" }
                    }
                }
            }
        }
    }
}

impl PartialEq for Backend {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.opened, &other.opened)
    }
}

/// Which entries the list shows.
#[derive(Clone, PartialEq)]
enum View {
    All,
    Favorites,
    Archived,
    Notebook(String),
    Tag(String),
    Day(chrono::NaiveDate),
}

/// The entry on the right.
#[derive(Clone, PartialEq)]
struct Open {
    /// As last saved, or as it will be saved once something is typed.
    entry: Entry,
    saved: bool,
    editing: bool,
    /// Goes up when the text boxes have to be filled again.
    fill: u32,
}

#[derive(Clone, PartialEq)]
enum Dialog {
    Connect,
    Settings,
    Notebook(Option<Notebook>),
    Delete,
    Versions,
}

#[derive(Clone, Copy)]
struct State {
    store: Signal<Arc<Store>>,
    worker: Signal<Handle>,
    entries: Signal<Vec<Rc<Entry>>>,
    notebooks: Signal<Vec<Notebook>>,
    status: Signal<Status>,
    view: Signal<View>,
    query: Signal<String>,
    open: Signal<Option<Open>>,
    dialog: Signal<Option<Dialog>>,
    look: Signal<Look>,
    problem: Signal<Option<String>>,
}

impl State {
    /// Shows a problem with the diary file, instead of losing it silently.
    fn check<T>(mut self, result: rusqlite::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.problem.set(Some(format!("The diary on this PC couldn't be saved or read: {error}.")));
                None
            }
        }
    }

    fn reload(mut self) {
        let store = self.store.read().clone();
        let Some(mut entries) = self.check(store.all::<Entry>()) else { return };
        let Some(mut notebooks) = self.check(store.all::<Notebook>()) else { return };
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.created_at));
        notebooks.sort_by_key(|notebook| (!notebook.is_default, notebook.name.to_lowercase()));
        self.entries.set(entries.into_iter().map(Rc::new).collect());
        self.notebooks.set(notebooks);
        self.refresh_open();
    }

    /// Brings the entry on the right up to date after a sync, unless someone is typing in it.
    fn refresh_open(mut self) {
        let Some(open) = self.open.read().clone() else { return };
        if !open.saved || self.worker.read().is_typing(&open.entry.id) {
            return;
        }
        let latest = self.entries.read().iter().find(|entry| entry.id == open.entry.id).cloned();
        match latest {
            Some(latest) if *latest == open.entry => {}
            Some(latest) => {
                let same_text = latest.title == open.entry.title && latest.content == open.entry.content;
                let fill = if same_text { open.fill } else { open.fill + 1 };
                self.open.set(Some(Open { entry: (*latest).clone(), fill, ..open }));
            }
            None => self.open.set(None),
        }
    }

    /// Puts a saved entry in the list and on the right, and sends it soon.
    fn saved(mut self, entry: Entry) {
        self.worker.read().changed();
        {
            let mut entries = self.entries.write();
            entries.retain(|other| other.id != entry.id);
            let at = entries.partition_point(|other| other.created_at > entry.created_at);
            entries.insert(at, Rc::new(entry.clone()));
        }
        let mut open = self.open.write();
        if let Some(open) = open.as_mut().filter(|open| open.entry.id == entry.id) {
            open.entry = entry;
            open.saved = true;
        }
    }

    fn save_text(self, title: Option<String>, content: Option<String>) {
        let Some(open) = self.open.read().clone() else { return };
        let title = title.unwrap_or_else(|| open.entry.title.clone());
        let content = content.unwrap_or_else(|| open.entry.content.clone());
        self.worker.read().typed(&open.entry.id);
        // Like the phone, never saves an entry with nothing in it.
        if (title.trim().is_empty() && content.trim().is_empty()) || (title == open.entry.title && content == open.entry.content) {
            return;
        }
        let store = self.store.read().clone();
        if let Some(entry) = self.check(store.save_text(&open.entry, &title, &content)) {
            self.saved(entry);
        }
    }

    /// After very fast typing, the last key presses may still be on their way from the text boxes.
    async fn save_what_is_on_screen(self) {
        let boxes = "const box = (id) => document.getElementById(id)?.value; return box('body') === undefined ? null : [box('title'), box('body')];";
        if let Ok(Some((title, content))) = document::eval(boxes).join::<Option<(String, String)>>().await {
            self.save_text(Some(title), Some(content));
        }
    }

    fn change(mut self, edit: impl FnOnce(&mut Entry)) {
        let Some(open) = self.open.read().clone() else { return };
        if !open.saved {
            // Nothing is typed yet, so this only changes what will be saved.
            if let Some(open) = self.open.write().as_mut() {
                edit(&mut open.entry);
            }
            return;
        }
        let store = self.store.read().clone();
        if let Some(Some(entry)) = self.check(store.change(&open.entry.id, edit)) {
            self.saved(entry);
        }
    }

    fn show(mut self, entry: &Entry) {
        self.stop_editing();
        self.open.set(Some(Open { entry: entry.clone(), saved: true, editing: false, fill: 0 }));
    }

    fn new_entry(mut self) {
        self.stop_editing();
        let notebooks = self.notebooks.read();
        let Some(first) = notebooks.first() else {
            drop(notebooks);
            return self.dialog.set(Some(Dialog::Connect));
        };
        let notebook = match &*self.view.read() {
            View::Notebook(id) => id.clone(),
            _ => first.id.clone(),
        };
        self.open.set(Some(Open { entry: Entry::new(&notebook), saved: false, editing: true, fill: 0 }));
    }

    fn edit(mut self) {
        if let Some(open) = self.open.write().as_mut() {
            open.editing = true;
            open.fill += 1;
        }
    }

    fn stop_editing(mut self) {
        self.worker.read().stopped_typing();
        let Some(open) = self.open.read().clone().filter(|open| open.editing) else { return };
        if !open.saved {
            return self.open.set(None);
        }
        // Like the phone, which trims the text when it saves.
        let (title, content) = (open.entry.title.trim(), open.entry.content.trim());
        if title != open.entry.title || content != open.entry.content {
            let store = self.store.read().clone();
            if let Some(entry) = self.check(store.save_text(&open.entry, title, content)) {
                self.saved(entry);
            }
        }
        if let Some(open) = self.open.write().as_mut() {
            open.editing = false;
        }
        self.worker.read().sync_now();
    }

    fn delete_open(mut self) {
        let Some(open) = self.open.read().clone() else { return };
        let store = self.store.read().clone();
        if self.check(store.delete_entry(&open.entry.id)).is_some() {
            self.entries.write().retain(|entry| entry.id != open.entry.id);
            self.open.set(None);
            self.worker.read().stopped_typing();
            self.worker.read().changed();
        }
    }
}

/// Runs work that goes online, away from the window's own thread.
async fn away<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (send, receive) = futures_channel::oneshot::channel();
    std::thread::spawn(move || drop(send.send(work())));
    receive.await.ok()
}

#[component]
fn Diary(backend: Backend) -> Element {
    let store = backend.opened.store.clone();
    let mut state = use_context_provider(|| State {
        look: Signal::new(Look::load(&store)),
        status: Signal::new(worker::saved_status(&store)),
        store: Signal::new(store),
        worker: Signal::new(backend.worker.clone()),
        entries: Signal::new(Vec::new()),
        notebooks: Signal::new(Vec::new()),
        view: Signal::new(View::All),
        query: Signal::new(String::new()),
        open: Signal::new(None),
        dialog: Signal::new(None),
        problem: Signal::new(None),
    });
    use_hook(|| state.reload());

    use_future(move || {
        let events = backend.events.lock().unwrap().take();
        async move {
            let Some(mut events) = events else { return };
            while let Some(event) = events.next().await {
                match event {
                    Event::Status(status) => state.status.set(status),
                    Event::DiaryChanged => state.reload(),
                }
            }
        }
    });

    use_future(move || async move {
        let mut keys = document::eval("window.diaryKeys = (key) => dioxus.send(key); await new Promise(() => {});");
        while let Ok(key) = keys.recv::<String>().await {
            match key.as_str() {
                "new" if state.dialog.peek().is_none() => state.new_entry(),
                "escape" if state.dialog.peek().is_some() => state.dialog.set(None),
                "escape" => state.stop_editing(),
                "edit" if state.dialog.peek().is_none() => state.edit(),
                _ => {}
            }
        }
    });

    let worker = backend.worker;
    use_wry_event_handler(move |event, _| match event {
        TaoEvent::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(12));
                std::process::exit(0);
            });
            let worker = worker.clone();
            spawn(async move {
                let too_long = away(|| std::thread::sleep(Duration::from_secs(3)));
                select(pin!(state.save_what_is_on_screen()), pin!(too_long)).await;
                std::thread::spawn(move || {
                    worker.finish(Duration::from_secs(8));
                    std::process::exit(0);
                });
            });
        }
        TaoEvent::WindowEvent { event: WindowEvent::Focused(true), .. } => worker.sync_now(),
        _ => {}
    });

    let look = state.look.read().clone();
    let status = state.status.read().clone();
    // Until the first diary arrives there is nothing to show but how to get it.
    let empty = state.notebooks.read().is_empty() && state.entries.read().is_empty();

    rsx! {
        div { class: "app", "data-theme": "{look.theme}", "data-font": "{look.font}", style: "--scale: {look.size}",
            if empty {
                dialogs::Welcome { status }
            } else {
                sidebar::Sidebar {}
                list::List {}
                editor::Pane {}
            }
            dialogs::Dialogs {}
            if let Some(problem) = state.problem.read().clone() {
                div { class: "toast", role: "alert",
                    span { "{problem}" }
                    button { onclick: move |_| state.problem.set(None), "Close" }
                }
            }
        }
    }
}

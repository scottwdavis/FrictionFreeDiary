use frictionfree_diary::api::{Ack, Api, Change, HttpApi, Page, Problem, Pulled, Pushed};
use frictionfree_diary::model::{Entry, Notebook, Record};
use frictionfree_diary::store::Store;
use frictionfree_diary::sync::{Outcome, run};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// Follows the rules of server/src/sync.ts. `works_with_the_real_server` checks the real one.
#[derive(Default)]
struct FakeServer {
    notebooks: RefCell<HashMap<String, Pulled<Notebook>>>,
    entries: RefCell<HashMap<String, Pulled<Entry>>>,
    history: RefCell<Vec<String>>,
    pushes: Cell<usize>,
    rev: Cell<i64>,
    lose_answer: Cell<bool>,
}

impl FakeServer {
    fn next(&self) -> i64 {
        self.rev.set(self.rev.get() + 1);
        self.rev.get()
    }

    /// An edit from the phone or from Claude.
    fn write(&self, entry: Entry, by: &str) {
        let pulled = Pulled { rev: self.next(), deleted: false, last_edited_by: by.into(), has_history: false, record: entry };
        self.entries.borrow_mut().insert(pulled.record.id.clone(), pulled);
    }

    fn write_notebook(&self, id: &str, name: &str) {
        let record = Notebook { id: id.into(), name: name.into(), ..Default::default() };
        let pulled = Pulled { rev: self.next(), deleted: false, last_edited_by: "owner".into(), has_history: false, record };
        self.notebooks.borrow_mut().insert(id.into(), pulled);
    }

    fn delete(&self, id: &str) {
        let rev = self.next();
        let mut entries = self.entries.borrow_mut();
        let entry = entries.get_mut(id).unwrap();
        *entry = Pulled { rev, deleted: true, record: Entry { id: id.into(), ..Default::default() }, ..entry.clone() };
    }

    fn entry(&self, id: &str) -> Pulled<Entry> {
        self.entries.borrow()[id].clone()
    }
}

impl Api for FakeServer {
    fn push(&self, notebooks: &[Change<Notebook>], entries: &[Change<Entry>]) -> Result<Pushed, Problem> {
        self.pushes.set(self.pushes.get() + 1);
        let mut acks = Pushed { notebooks: vec![], entries: vec![] };
        for change in notebooks {
            let Change::Save { record, .. } = change else { continue };
            self.write_notebook(&record.id, &record.name);
            acks.notebooks.push(Ack { id: record.id.clone(), rev: self.rev.get(), last_edited_by: "owner".into(), has_history: false });
        }
        for change in entries {
            match change {
                Change::Delete { id, .. } => self.delete(id),
                Change::Save { base_rev, record } => {
                    let old = self.entries.borrow().get(&record.id).cloned();
                    if let Some(old) = old.filter(|old| !old.deleted) {
                        if (old.rev != *base_rev || old.last_edited_by == "claude") && old.record.content != record.content {
                            self.history.borrow_mut().push(old.record.content);
                        }
                    }
                    self.write(record.clone(), "owner");
                    acks.entries.push(Ack { id: record.id.clone(), rev: self.rev.get(), last_edited_by: "owner".into(), has_history: false });
                }
            }
        }
        if self.lose_answer.get() { Err(Problem::Other("lost".into())) } else { Ok(acks) }
    }

    // One entry to a page, to exercise paging.
    fn pull(&self, since: i64) -> Result<Page, Problem> {
        let mut entries: Vec<_> = self.entries.borrow().values().filter(|entry| entry.rev > since).cloned().collect();
        entries.sort_by_key(|entry| entry.rev);
        let more = entries.len() > 1;
        entries.truncate(1);
        Ok(Page {
            notebooks: self.notebooks.borrow().values().filter(|notebook| notebook.rev > since).cloned().collect(),
            next: if more { entries[0].rev } else { self.rev.get().max(since) },
            entries,
            more,
        })
    }
}

struct Pc<'a, A: Api> {
    api: &'a A,
    store: Store,
    cursor: Cell<i64>,
    open: RefCell<Option<String>>,
    _folder: tempfile::TempDir,
}

impl<'a, A: Api> Pc<'a, A> {
    fn new(api: &'a A) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("diary.db"), &"ab".repeat(32)).unwrap();
        Pc { api, store, cursor: Cell::new(0), open: RefCell::new(None), _folder: folder }
    }

    fn try_sync(&self) -> Result<Outcome, Problem> {
        let outcome = run(&self.store, self.api, self.cursor.get(), &|id| self.open.borrow().as_deref() == Some(id))?;
        self.cursor.set(outcome.cursor);
        Ok(outcome)
    }

    fn sync(&self) -> Outcome {
        self.try_sync().unwrap()
    }

    fn entry(&self, id: &str) -> Option<Entry> {
        self.store.get(id).unwrap()
    }

    fn text(&self, id: &str) -> Option<String> {
        self.entry(id).map(|entry| entry.content)
    }

    fn write(&self, id: &str, content: &str) {
        let base = self.entry(id).unwrap_or_else(|| entry(id, ""));
        self.store.save_text(&base, "Title", content).unwrap();
    }
}

fn entry(id: &str, content: &str) -> Entry {
    Entry { id: id.into(), title: "Title".into(), content: content.into(), ..Entry::new("personal") }
}

/// A server that a phone has already sent a diary to.
fn server() -> FakeServer {
    let server = FakeServer::default();
    server.write_notebook("personal", "Personal");
    server.write(Entry { photo_count: 2, latitude: Some(51.50072901234567), ..entry("a", "One") }, "owner");
    server
}

#[test]
fn brings_the_diary_and_sends_nothing_back() {
    let server = server();
    server.write(entry("b", "Two"), "claude");
    let pc = Pc::new(&server);
    assert!(pc.sync().changed);

    assert_eq!(pc.entry("a").unwrap(), server.entry("a").record);
    assert_eq!(pc.store.state::<Entry>("b").unwrap().unwrap().last_edited_by, "claude");
    assert!(!pc.sync().changed);
    assert_eq!(server.pushes.get(), 0);
}

#[test]
fn sends_only_changes_and_keeps_what_it_cannot_show() {
    let server = server();
    let pc = Pc::new(&server);
    pc.sync();
    pc.write("a", "Changed #walk");
    pc.write("new", "New");
    pc.sync();
    pc.sync();

    assert_eq!(server.pushes.get(), 1);
    let sent = server.entry("a").record;
    assert_eq!((sent.content.as_str(), sent.photo_count, sent.latitude), ("Changed #walk", 2, Some(51.50072901234567)));
    assert_eq!(sent.tags, ["walk"]);
    assert_eq!(server.entry("new").record.content, "New");
    assert!(server.history.borrow().is_empty());
}

#[test]
fn waits_for_the_phone_to_go_first() {
    let server = FakeServer::default();
    let pc = Pc::new(&server);
    pc.write("a", "Written early");
    assert!(pc.sync().waiting);
    assert_eq!(server.pushes.get(), 0);

    server.write_notebook("personal", "Personal");
    assert!(!pc.sync().waiting);
    assert_eq!(server.entry("a").record.content, "Written early");
}

#[test]
fn this_pc_wins_a_conflict_and_the_other_text_is_kept() {
    let server = server();
    let pc = Pc::new(&server);
    pc.sync();
    server.write(entry("a", "Phone's"), "owner");
    pc.write("a", "PC's");
    pc.sync();

    assert_eq!(pc.text("a").unwrap(), "PC's");
    assert_eq!(server.entry("a").record.content, "PC's");
    assert_eq!(*server.history.borrow(), ["Phone's"]);
}

#[test]
fn typing_over_a_text_that_sync_just_replaced_is_a_conflict_too() {
    let server = server();
    let pc = Pc::new(&server);
    pc.sync();
    let base = pc.entry("a").unwrap();
    server.write(entry("a", "Phone's"), "owner");
    pc.sync();
    pc.store.save_text(&base, "Title", "One and more").unwrap();
    pc.sync();

    assert_eq!(server.entry("a").record.content, "One and more");
    assert_eq!(*server.history.borrow(), ["Phone's"]);
}

#[test]
fn deletions_go_both_ways() {
    let server = server();
    server.write(entry("b", "Two"), "owner");
    let pc = Pc::new(&server);
    pc.sync();
    server.delete("a");
    pc.store.delete_entry("b").unwrap();
    pc.sync();
    pc.sync();

    assert_eq!(pc.text("a"), None);
    assert_eq!(pc.text("b"), None);
    assert!(server.entry("b").deleted);
}

#[test]
fn an_edit_beats_a_deletion() {
    let server = server();
    server.write(entry("b", "Two"), "owner");
    let pc = Pc::new(&server);
    pc.sync();
    server.delete("a");
    pc.write("a", "Still wanted");
    server.write(entry("b", "Edited on the phone"), "owner");
    pc.store.delete_entry("b").unwrap();
    pc.sync();

    assert_eq!(server.entry("a").record.content, "Still wanted");
    assert!(!server.entry("a").deleted);
    assert_eq!(pc.text("b").unwrap(), "Edited on the phone");
    assert!(!server.entry("b").deleted);
}

#[test]
fn recovers_when_the_answer_is_lost() {
    let server = server();
    let pc = Pc::new(&server);
    pc.sync();
    pc.write("a", "Two");
    server.lose_answer.set(true);
    assert!(pc.try_sync().is_err());
    server.lose_answer.set(false);
    pc.write("a", "Three");
    pc.sync();
    let pushes = server.pushes.get();
    pc.sync();

    assert_eq!(server.entry("a").record.content, "Three");
    assert_eq!(server.pushes.get(), pushes);
}

#[test]
fn leaves_an_entry_alone_while_it_is_being_typed_in() {
    let server = server();
    let pc = Pc::new(&server);
    pc.sync();
    server.write(entry("a", "Claude's"), "claude");
    server.write(entry("b", "Two"), "owner");
    *pc.open.borrow_mut() = Some("a".into());
    pc.sync();
    assert_eq!(pc.text("a").unwrap(), "One");
    assert_eq!(pc.text("b").unwrap(), "Two");

    *pc.open.borrow_mut() = None;
    pc.sync();
    assert_eq!(pc.text("a").unwrap(), "Claude's");
}

#[test]
fn an_empty_diary_never_deletes_the_online_copy() {
    let server = server();
    for i in 0..12 {
        server.write(entry(&format!("e{i}"), "Text"), "owner");
    }
    let pc = Pc::new(&server);
    pc.sync();
    for entry in pc.store.all::<Entry>().unwrap() {
        pc.store.delete_entry(&entry.id).unwrap();
    }
    assert!(pc.try_sync().is_err());
    assert_eq!(server.entries.borrow().values().filter(|entry| entry.deleted).count(), 0);
}

#[test]
fn connecting_again_after_the_online_copy_was_erased_merges() {
    let old = server();
    old.write(entry("only-here", "Kept"), "owner");
    let pc = Pc::new(&old);
    pc.sync();

    // Revisions carry on after an erase, and the phone sends its diary again.
    let new = FakeServer::default();
    new.rev.set(old.rev.get() + 1);
    let pc = Pc { api: &new, store: pc.store, cursor: Cell::new(0), open: RefCell::new(None), _folder: pc._folder };
    assert!(pc.sync().waiting);
    assert_eq!(pc.text("a").unwrap(), "One");
    new.write_notebook("personal", "Personal");
    new.write(entry("a", "Newer from the phone"), "owner");
    pc.sync();

    assert_eq!(pc.text("a").unwrap(), "Newer from the phone");
    assert_eq!(new.entry("only-here").record.content, "Kept");
}

#[test]
fn follows_changes_to_notebooks() {
    let server = server();
    server.write_notebook("trips", "Trips");
    let pc = Pc::new(&server);
    pc.sync();
    server.write_notebook("trips", "Travel");
    let id = "personal";
    let mut mine = pc.store.get::<Notebook>(id).unwrap().unwrap();
    mine.name = "Me".into();
    pc.store.save_notebook(&mine).unwrap();
    pc.sync();
    assert_eq!(pc.store.get::<Notebook>("trips").unwrap().unwrap().name, "Travel");
    assert_eq!(server.notebooks.borrow()[id].record.name, "Me");

    let rev = server.next();
    server.notebooks.borrow_mut().get_mut("trips").map(|notebook| (notebook.rev, notebook.deleted) = (rev, true));
    pc.sync();
    assert_eq!(pc.store.get::<Notebook>("trips").unwrap(), None);
}

#[test]
fn the_file_is_encrypted() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("diary.db");
    let store = Store::open(&path, &"ab".repeat(32)).unwrap();
    store.save_text(&entry("a", ""), "Title", "a very private thought").unwrap();
    for file in std::fs::read_dir(folder.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        for plain in [&b"SQLite format 3"[..], b"private"] {
            assert!(!bytes.windows(plain.len()).any(|window| window == plain));
        }
    }
    drop(store);
    assert!(Store::open(&path, &"cd".repeat(32)).is_err());
    assert!(Store::open(&path, &"ab".repeat(32)).is_ok());
}

/// Runs when a server is given, as in the GitHub check. It erases that server's diary at the end.
#[test]
fn works_with_the_real_server() {
    let Ok(address) = std::env::var("DIARY_TEST_SERVER") else { return };
    let connect = |key: &str| HttpApi::new(&address, None).connect(key);
    assert_eq!(connect("wrong"), Err(Problem::Other("That owner key isn't right.".into())));
    let token = connect(&std::env::var("DIARY_TEST_KEY").unwrap()).unwrap();
    let api = HttpApi::new(&address, Some(&token));

    let first = Pc::new(&api);
    first.write("early", "Written before the phone connected");
    assert!(first.sync().waiting);

    // The phone's part: it sends its notebooks before anything else.
    let personal = Notebook { id: "personal".into(), name: "Personal".into(), icon: "book".into(), ..Default::default() };
    api.push(&[Change::Save { base_rev: 0, record: personal }], &[]).unwrap();
    for i in 0..130 {
        first.write(&format!("e{i}"), &format!("Text {i} #tag ✨"));
    }
    first.store.change("e5", |entry| {
        entry.latitude = Some(51.50072901234567);
        entry.is_favorite = true;
    }).unwrap();
    first.store.delete_entry("e0").unwrap();
    first.sync();
    first.store.delete_entry("e2").unwrap();
    first.sync();

    let second = Pc::new(&api);
    second.sync();
    assert_eq!(second.store.all::<Entry>().unwrap().len(), 129);
    assert_eq!(second.entry("e5").unwrap().hash(), first.entry("e5").unwrap().hash());
    assert_eq!(second.text("e2"), None);
    assert!(!second.sync().changed);

    // The two conflict, and the text that loses is kept.
    first.write("e3", "From the first");
    first.sync();
    second.write("e3", "From the second");
    second.sync();
    first.sync();
    assert_eq!(first.text("e3").unwrap(), "From the second");
    let versions = api.versions("e3").unwrap();
    assert_eq!(versions.iter().map(|version| version.content.as_str()).collect::<Vec<_>>(), ["From the first"]);
    assert!(first.store.state::<Entry>("e3").unwrap().unwrap().has_history);

    // The same, when the first types over what sync just brought.
    let base = first.entry("e4").unwrap();
    second.write("e4", "Second again");
    second.sync();
    first.sync();
    first.store.save_text(&base, "Title", "First again").unwrap();
    first.sync();
    assert_eq!(api.versions("e4").unwrap()[0].content, "Second again");

    let agent = ureq::agent();
    let erase = agent.post(format!("{address}/sync/erase")).header("Authorization", format!("Bearer {token}"));
    erase.send("{}").unwrap();
    assert_eq!(first.try_sync(), Err(Problem::NotConnected));
    assert_eq!(first.store.all::<Entry>().unwrap().len(), 129);
}

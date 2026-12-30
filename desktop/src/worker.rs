//! Decides when to sync, and holds the connection to the owner's server.
use crate::api::{HttpApi, Problem, Version, server_address};
use crate::model::now;
use crate::store::Store;
use crate::sync;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ADDRESS: &str = "sync_address";
const TOKEN: &str = "sync_token";
const CURSOR: &str = "sync_cursor";
const LAST_SYNC: &str = "sync_last";

const EVERY: Duration = Duration::from_secs(60);
const AFTER_A_CHANGE: Duration = Duration::from_secs(3);
/// An entry counts as open for this long after the last key press.
const TYPING: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub address: Option<String>,
    pub running: bool,
    pub last_sync: Option<i64>,
    pub problem: Option<String>,
    pub waiting: bool,
}

pub enum Event {
    Status(Status),
    /// Sync changed the diary on this PC.
    DiaryChanged,
}

enum Order {
    Changed,
    SyncNow,
    Finish(Sender<()>),
}

/// The window's side of the worker.
#[derive(Clone)]
pub struct Handle {
    store: Arc<Store>,
    orders: Sender<Order>,
    typing: Arc<Mutex<Option<(String, Instant)>>>,
    unsent: Arc<AtomicBool>,
}

pub fn start(store: Arc<Store>, notify: impl Fn(Event) + Send + 'static) -> Handle {
    let (orders, inbox) = channel();
    let typing = Arc::new(Mutex::new(None));
    let unsent = Arc::new(AtomicBool::new(true));
    let worker = Worker { store: store.clone(), typing: typing.clone(), unsent: unsent.clone(), notify, status: Status::default() };
    std::thread::spawn(move || worker.run(inbox));
    Handle { store, orders, typing, unsent }
}

/// Reads the connection from the diary file, without going online.
pub fn saved_status(store: &Store) -> Status {
    let setting = |name| store.setting(name).ok().flatten();
    Status { address: setting(ADDRESS), last_sync: setting(LAST_SYNC).and_then(|time| time.parse().ok()), ..Default::default() }
}

fn api(store: &Store) -> Result<HttpApi, Problem> {
    let address = store.setting(ADDRESS)?.ok_or(Problem::NotConnected)?;
    let token = store.setting(TOKEN)?.ok_or(Problem::NotConnected)?;
    Ok(HttpApi::new(&address, Some(&token)))
}

/// Keeps the diary and what was last confirmed, so that connecting again merges instead of starting over.
fn forget(store: &Store) -> Result<(), Problem> {
    for name in [TOKEN, ADDRESS, CURSOR] {
        store.set(name, None)?;
    }
    Ok(())
}

impl Handle {
    /// Call after every change to the diary.
    pub fn changed(&self) {
        self.unsent.store(true, Ordering::SeqCst);
        let _ = self.orders.send(Order::Changed);
    }

    pub fn typed(&self, entry_id: &str) {
        *self.typing.lock().unwrap() = Some((entry_id.into(), Instant::now()));
    }

    pub fn stopped_typing(&self) {
        *self.typing.lock().unwrap() = None;
    }

    pub fn is_typing(&self, entry_id: &str) -> bool {
        is_typing(&self.typing, entry_id)
    }

    pub fn sync_now(&self) {
        let _ = self.orders.send(Order::SyncNow);
    }

    /// Goes online, so don't call it from the window's own thread.
    pub fn connect(&self, address: &str, owner_key: &str) -> Result<(), String> {
        let address = server_address(address).ok_or("Enter the address of your diary server, starting with https://")?;
        let token = HttpApi::new(&address, None).connect(owner_key).map_err(|problem| problem.to_string())?;
        let save = || {
            self.store.set(CURSOR, None)?;
            self.store.set(TOKEN, Some(&token))?;
            self.store.set(ADDRESS, Some(&address))
        };
        save().map_err(|error| Problem::from(error).to_string())?;
        self.sync_now();
        Ok(())
    }

    pub fn disconnect(&self) -> Result<(), String> {
        forget(&self.store).map_err(|problem| problem.to_string())?;
        self.sync_now();
        Ok(())
    }

    /// Goes online, so don't call it from the window's own thread.
    pub fn versions(&self, entry_id: &str) -> Result<Vec<Version>, String> {
        api(&self.store).and_then(|api| api.versions(entry_id)).map_err(|problem| problem.to_string())
    }

    /// Sends the last changes before the app closes. Whatever doesn't make it is sent next time.
    pub fn finish(&self, limit: Duration) {
        self.stopped_typing();
        if self.unsent.load(Ordering::SeqCst) {
            let (done, wait) = channel();
            let _ = self.orders.send(Order::Finish(done));
            let _ = wait.recv_timeout(limit);
        }
    }
}

fn is_typing(typing: &Mutex<Option<(String, Instant)>>, entry_id: &str) -> bool {
    typing.lock().unwrap().as_ref().is_some_and(|(id, at)| id == entry_id && at.elapsed() < TYPING)
}

struct Worker<N: Fn(Event)> {
    store: Arc<Store>,
    typing: Arc<Mutex<Option<(String, Instant)>>>,
    unsent: Arc<AtomicBool>,
    notify: N,
    status: Status,
}

impl<N: Fn(Event)> Worker<N> {
    fn run(mut self, inbox: Receiver<Order>) {
        self.sync();
        let mut next = Instant::now() + EVERY;
        loop {
            match inbox.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Order::Changed) => {
                    // While someone types, this keeps the next sync from starting too often, but never later than planned.
                    next = next.min(Instant::now() + AFTER_A_CHANGE);
                    continue;
                }
                Ok(Order::Finish(done)) => {
                    self.sync();
                    let _ = done.send(());
                    return;
                }
                Ok(Order::SyncNow) | Err(RecvTimeoutError::Timeout) => self.sync(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            next = Instant::now() + EVERY;
        }
    }

    fn sync(&mut self) {
        self.status = Status { problem: self.status.problem.take(), waiting: self.status.waiting, ..saved_status(&self.store) };
        if self.status.address.is_none() {
            self.status.waiting = false;
            (self.notify)(Event::Status(self.status.clone()));
            return;
        }
        self.status.running = true;
        (self.notify)(Event::Status(self.status.clone()));

        self.unsent.store(false, Ordering::SeqCst);
        let result = self.sync_once();
        if result.is_err() {
            self.unsent.store(true, Ordering::SeqCst);
        }
        let saved = saved_status(&self.store);
        self.status = match result {
            Ok(outcome) => Status {
                waiting: outcome.waiting,
                problem: (outcome.too_long > 0)
                    .then(|| format!("{} of your entries can't sync because they are too long.", outcome.too_long)),
                ..saved
            },
            Err(problem) => Status { problem: Some(problem.to_string()), waiting: self.status.waiting, ..saved },
        };
        (self.notify)(Event::Status(self.status.clone()));
    }

    fn sync_once(&self) -> Result<sync::Outcome, Problem> {
        let cursor = self.store.setting(CURSOR)?.and_then(|cursor| cursor.parse().ok()).unwrap_or(0);
        let token = self.store.setting(TOKEN)?;
        let result = sync::run(&self.store, &api(&self.store)?, cursor, &|id| is_typing(&self.typing, id));
        // Even a sync that failed part-way may have brought something.
        if !matches!(&result, Ok(outcome) if !outcome.changed) {
            (self.notify)(Event::DiaryChanged);
        }
        // The owner may have connected or disconnected meanwhile, and then this result is out of date.
        if self.store.setting(TOKEN)? == token {
            match &result {
                Ok(outcome) => {
                    self.store.set(CURSOR, Some(&outcome.cursor.to_string()))?;
                    self.store.set(LAST_SYNC, Some(&now().to_string()))?;
                }
                Err(Problem::NotConnected) => forget(&self.store)?,
                Err(_) => {}
            }
        }
        result
    }
}

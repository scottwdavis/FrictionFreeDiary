use crate::api::{Ack, Api, Change, Problem, Pulled};
use crate::model::{Entry, Notebook};
use crate::store::{State, Store, Stored, delete, delete_state, get, get_state, put_state};
use std::collections::HashSet;

const MAX_ENTRIES: usize = 100;
const BATCH_BYTES: usize = 256_000;
const MAX_ENTRY_BYTES: usize = 1_500_000;
const MANY: usize = 10;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub cursor: i64,
    /// Whether anything on this PC changed.
    pub changed: bool,
    /// Nothing is online yet, so nothing was sent either: the phone has to go first.
    pub waiting: bool,
    pub too_long: usize,
}

/// Brings the server's changes to this PC, then sends this PC's changes.
///
/// If both changed the same entry, this PC's version wins and the server keeps the other in its history.
/// An edit always beats a deletion. Safe to stop at any point and run again from the same cursor.
/// `is_open` names an entry that is being typed in, which waits for a later sync.
pub fn run(store: &Store, api: &impl Api, cursor: i64, is_open: &dyn Fn(&str) -> bool) -> Result<Outcome, Problem> {
    let mut outcome = pull(store, api, cursor, is_open)?;
    if outcome.waiting {
        // Sending anything now could replace the phone's own notebooks when it first connects.
        return Ok(outcome);
    }
    outcome.too_long = push(store, api)?;
    Ok(outcome)
}

fn pull(store: &Store, api: &impl Api, cursor: i64, is_open: &dyn Fn(&str) -> bool) -> Result<Outcome, Problem> {
    let mut since = cursor;
    let mut changed = false;
    let mut first_held = i64::MAX;
    let mut seen_notebooks = HashSet::new();
    let mut seen_entries = HashSet::new();
    loop {
        let page = api.pull(since)?;
        changed |= store.write(|db| {
            let mut changed = false;
            for remote in &page.notebooks {
                seen_notebooks.insert(remote.record.id.clone());
                changed |= apply(db, remote)?;
            }
            for remote in &page.entries {
                seen_entries.insert(remote.record.id.clone());
                if is_open(&remote.record.id) {
                    first_held = first_held.min(remote.rev);
                } else {
                    changed |= apply(db, remote)?;
                }
            }
            Ok(changed)
        })?;
        if !page.more {
            // The held entry comes again, because the next sync starts just before it.
            since = page.next.min(first_held - 1);
            break;
        }
        if page.next <= since {
            return Err(Problem::Other("The server's answer wasn't in the expected form.".into()));
        }
        since = page.next;
    }
    if cursor == 0 {
        if seen_notebooks.is_empty() {
            return Ok(Outcome { cursor: 0, changed, waiting: true, too_long: 0 });
        }
        // The online copy was started again. What it lacks is sent as new, because this PC may hold the only copy.
        forget_unseen::<Notebook>(store, &seen_notebooks)?;
        forget_unseen::<Entry>(store, &seen_entries)?;
    }
    Ok(Outcome { cursor: since, changed, ..Default::default() })
}

fn forget_unseen<T: Stored>(store: &Store, seen: &HashSet<String>) -> Result<(), Problem> {
    let states = store.states::<T>()?;
    store.write(|db| states.keys().filter(|id| !seen.contains(*id)).try_for_each(|id| delete_state::<T>(db, id)))?;
    Ok(())
}

/// Returns whether the record on this PC changed.
fn apply<T: Stored>(db: &rusqlite::Transaction, remote: &Pulled<T>) -> rusqlite::Result<bool> {
    let id = remote.record.id();
    let state = get_state::<T>(db, id)?;
    if state.as_ref().is_some_and(|state| state.rev >= remote.rev) {
        return Ok(false);
    }
    let known = state.as_ref().map(|state| state.hash.as_str());
    let local = get::<T>(db, id)?.map(|local| local.hash());

    if remote.deleted {
        if local.is_some() && local.as_deref() != known {
            return Ok(false); // Edited here since, so the push that follows brings it back.
        }
        delete::<T>(db, id)?;
        delete_state::<T>(db, id)?;
        return Ok(local.is_some());
    }

    let hash = remote.record.hash();
    let take = match &local {
        Some(local) if *local == hash => false,
        Some(local) if Some(local.as_str()) != known => return Ok(false), // Edited in both places: this PC's version is sent.
        None if known == Some(&hash) => return Ok(false), // Deleted here, and not edited elsewhere: the deletion is sent.
        _ => true,
    };
    if take {
        remote.record.write(db)?;
    }
    put_state::<T>(
        db,
        &State {
            id: id.into(),
            rev: remote.rev,
            hash,
            last_edited_by: remote.last_edited_by.clone(),
            has_history: remote.has_history,
        },
    )?;
    Ok(true)
}

/// Everything on this PC that differs from what the server last confirmed.
fn changes<T: Stored>(store: &Store) -> Result<Vec<Change<T>>, Problem> {
    let records = store.all::<T>()?;
    let states = store.states::<T>()?;
    if records.is_empty() && states.len() >= MANY {
        return Err(Problem::Other(
            "The diary on this PC is empty, so sync stopped rather than delete the online copy.".into(),
        ));
    }
    let here: HashSet<&str> = records.iter().map(|record| record.id()).collect();
    let deleted = states
        .values()
        .filter(|state| !here.contains(state.id.as_str()))
        .map(|state| Change::Delete { base_rev: state.rev, id: state.id.clone() });
    let saved = records.iter().filter_map(|record| {
        let state = states.get(record.id());
        (state.map(|state| &state.hash) != Some(&record.hash()))
            .then(|| Change::Save { base_rev: state.map_or(0, |state| state.rev), record: record.clone() })
    });
    Ok(saved.chain(deleted).collect())
}

/// Returns how many entries are too long to send.
fn push(store: &Store, api: &impl Api) -> Result<usize, Problem> {
    let notebooks = changes::<Notebook>(store)?;
    let entries = changes::<Entry>(store)?;
    for batch in notebooks.chunks(MAX_ENTRIES) {
        confirm(store, batch, &api.push(batch, &[])?.notebooks)?;
    }

    let mut too_long = 0;
    let mut batch = Vec::new();
    let mut batch_bytes = 0;
    let send = |batch: &mut Vec<Change<Entry>>| -> Result<(), Problem> {
        if !batch.is_empty() {
            confirm(store, batch, &api.push(&[], batch)?.entries)?;
            batch.clear();
        }
        Ok(())
    };
    for change in entries {
        let bytes = change.to_json().to_string().len();
        if bytes > MAX_ENTRY_BYTES {
            too_long += 1;
            continue;
        }
        if batch.len() == MAX_ENTRIES || batch_bytes + bytes > BATCH_BYTES {
            send(&mut batch)?;
            batch_bytes = 0;
        }
        batch.push(change);
        batch_bytes += bytes;
    }
    send(&mut batch)?;
    Ok(too_long)
}

/// Remembers what the server confirmed. The hash is of what was sent, so an edit made meanwhile still counts as a change.
fn confirm<T: Stored>(store: &Store, sent: &[Change<T>], acks: &[Ack]) -> Result<(), Problem> {
    store.write(|db| {
        for change in sent {
            match change {
                Change::Delete { id, .. } => delete_state::<T>(db, id)?,
                Change::Save { record, .. } => {
                    if let Some(ack) = acks.iter().find(|ack| ack.id == record.id()) {
                        put_state::<T>(
                            db,
                            &State {
                                id: ack.id.clone(),
                                rev: ack.rev,
                                hash: record.hash(),
                                last_edited_by: ack.last_edited_by.clone(),
                                has_history: ack.has_history,
                            },
                        )?;
                    }
                }
            }
        }
        Ok(())
    })?;
    Ok(())
}

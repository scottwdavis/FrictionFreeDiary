//! Where the diary lives on this PC, and the key that opens it.
use crate::store::Store;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SERVICE: &str = "FrictionFree Diary";
const ACCOUNT: &str = "Diary file key";

/// The folder that holds the diary file and the window's own files.
pub fn folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("FRICTIONFREE_DIARY_DIR") {
        return folder.into();
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share"))
    };
    base.unwrap_or_else(std::env::temp_dir).join("FrictionFreeDiary")
}

/// Held for as long as the app is open, so that two windows never edit the same diary.
pub struct Opened {
    pub store: Arc<Store>,
    _lock: File,
}

pub fn open(folder: &Path) -> Result<Opened, String> {
    let couldnt = |error: std::io::Error| format!("The diary folder can't be used: {error}.");
    fs::create_dir_all(folder).map_err(couldnt)?;
    let lock = File::create(folder.join("open.lock")).map_err(couldnt)?;
    // A window that was just closed may still be sending its last changes.
    let start = Instant::now();
    while lock.try_lock().is_err() {
        if start.elapsed() > Duration::from_secs(13) {
            return Err("FrictionFree Diary is already open.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let path = folder.join("diary.db");
    let key = file_key(path.exists())?;
    let store = Store::open(&path, &key).map_err(|_| {
        format!("The diary file on this PC can't be opened. Nothing was changed. The file is {}.", path.display())
    })?;
    Ok(Opened { store: Arc::new(store), _lock: lock })
}

/// The key is random and kept by Windows for this user account. It is never replaced while a diary file exists.
fn file_key(diary_exists: bool) -> Result<String, String> {
    #[cfg(debug_assertions)] // For trying the app where there is no credential store.
    if let Ok(key) = std::env::var("FRICTIONFREE_DIARY_DEBUG_KEY") {
        return Ok(key);
    }
    let refused = |error: keyring::Error| format!("Windows Credential Manager can't be used: {error}.");
    let entry = keyring::Entry::new(SERVICE, ACCOUNT).map_err(refused)?;
    match entry.get_password() {
        Ok(key) => Ok(key),
        Err(keyring::Error::NoEntry) if diary_exists => Err(
            "The key to the diary on this PC is missing from Windows Credential Manager, so it can't be opened. \
             Nothing was changed. Your phone and the online copy are not affected."
                .into(),
        ),
        Err(keyring::Error::NoEntry) => {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|error| format!("Windows couldn't create a key: {error}."))?;
            let key: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            entry.set_password(&key).map_err(refused)?;
            Ok(key)
        }
        Err(error) => Err(refused(error)),
    }
}

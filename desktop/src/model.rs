use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A notebook, as the server sends and stores it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notebook {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub color_hex: String,
    pub created_at: i64,
    pub is_default: bool,
}

/// An entry, as the server sends and stores it. Photos stay on the phone, so there is only a count of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub content: String,
    pub notebook_id: String,
    pub tags: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub location_name: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub mood_emoji: Option<String>,
    pub color_hex: String,
    pub photo_count: i64,
    pub is_pinned: bool,
    pub is_favorite: bool,
    pub is_archived: bool,
}

pub const NO_COLOR: &str = "#00000000";

impl Entry {
    pub fn new(notebook_id: &str) -> Self {
        let now = now();
        Entry {
            id: uuid::Uuid::new_v4().to_string(),
            notebook_id: notebook_id.into(),
            created_at: now,
            updated_at: now,
            color_hex: NO_COLOR.into(),
            ..Default::default()
        }
    }

    /// The title and text together, for finding tags.
    pub fn text(&self) -> String {
        format!("{}\n{}", self.content, self.title)
    }
}

/// Something that is synced. The hash shows whether it changed since the server last confirmed it.
pub trait Record: Clone + Serialize {
    const KIND: &'static str;
    fn id(&self) -> &str;
    fn hash(&self) -> String;
}

fn sha256(value: &impl Serialize) -> String {
    let json = serde_json::to_vec(value).expect("a record is always valid JSON");
    Sha256::digest(json).iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Record for Notebook {
    const KIND: &'static str = "notebook";
    fn id(&self) -> &str {
        &self.id
    }
    fn hash(&self) -> String {
        sha256(self)
    }
}

impl Record for Entry {
    const KIND: &'static str = "entry";
    fn id(&self) -> &str {
        &self.id
    }
    /// Leaves out the update time, which only ever changes along with something else.
    fn hash(&self) -> String {
        let mut entry = self.clone();
        entry.updated_at = 0;
        entry.tags.sort();
        sha256(&entry)
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

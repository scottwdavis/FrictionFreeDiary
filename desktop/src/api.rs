use crate::model::{Entry, Notebook, Record};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::fmt;
use std::time::Duration;

/// A record from the server. A deleted one has only an id and a revision.
#[derive(Clone, Debug, Deserialize)]
pub struct Pulled<T> {
    pub rev: i64,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default = "owner")]
    pub last_edited_by: String,
    #[serde(default)]
    pub has_history: bool,
    #[serde(flatten)]
    pub record: T,
}

fn owner() -> String {
    "owner".into()
}

#[derive(Clone, Debug, Deserialize)]
pub struct Page {
    pub notebooks: Vec<Pulled<Notebook>>,
    pub entries: Vec<Pulled<Entry>>,
    pub next: i64,
    pub more: bool,
}

/// What to send: the record or its deletion, and the revision that the change was based on.
#[derive(Clone, Debug)]
pub enum Change<T> {
    Save { base_rev: i64, record: T },
    Delete { base_rev: i64, id: String },
}

impl<T: Record> Change<T> {
    pub fn to_json(&self) -> Value {
        match self {
            Change::Save { base_rev, record } => {
                let mut value = serde_json::to_value(record).expect("a record is always valid JSON");
                value["base_rev"] = json!(base_rev);
                value["deleted"] = json!(false);
                value
            }
            Change::Delete { base_rev, id } => json!({ "id": id, "base_rev": base_rev, "deleted": true }),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Ack {
    pub id: String,
    pub rev: i64,
    #[serde(default = "owner")]
    pub last_edited_by: String,
    #[serde(default)]
    pub has_history: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Pushed {
    pub notebooks: Vec<Ack>,
    pub entries: Vec<Ack>,
}

/// An earlier text of an entry, kept by the server.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Version {
    pub title: String,
    pub content: String,
    pub edited_by: String,
    pub saved_at: i64,
}

/// A problem, in words for the owner.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// The server no longer knows this PC.
    NotConnected,
    Other(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Problem::NotConnected => f.write_str("This PC is no longer connected. Connect it again to keep syncing."),
            Problem::Other(message) => f.write_str(message),
        }
    }
}

impl From<rusqlite::Error> for Problem {
    fn from(error: rusqlite::Error) -> Self {
        Problem::Other(format!("The diary on this PC couldn't be read or saved ({error})."))
    }
}

pub trait Api {
    fn push(&self, notebooks: &[Change<Notebook>], entries: &[Change<Entry>]) -> Result<Pushed, Problem>;
    fn pull(&self, since: i64) -> Result<Page, Problem>;
}

pub struct HttpApi {
    agent: ureq::Agent,
    address: String,
    token: Option<String>,
}

const MAX_ANSWER: u64 = 64 * 1024 * 1024;

impl HttpApi {
    pub fn new(address: &str, token: Option<&str>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(90)))
            // A redirect could carry the diary to another server.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .build()
            .into();
        HttpApi { agent, address: address.into(), token: token.map(Into::into) }
    }

    /// Exchanges the owner key for this PC's own token, so the key is never stored.
    pub fn connect(&self, owner_key: &str) -> Result<String, Problem> {
        #[derive(Deserialize)]
        struct Token {
            token: String,
        }
        self.post::<Token>("connect", &json!({ "owner_key": owner_key.trim() })).map(|answer| answer.token)
    }

    pub fn versions(&self, entry_id: &str) -> Result<Vec<Version>, Problem> {
        #[derive(Deserialize)]
        struct Versions {
            versions: Vec<Version>,
        }
        let request = self.agent.get(self.url("versions")).query("entry_id", entry_id);
        self.answer::<Versions>(self.signed(request).call()).map(|answer| answer.versions)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/sync/{path}", self.address)
    }

    fn signed<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(token) => request.header("Authorization", format!("Bearer {token}")),
            None => request,
        }
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Problem> {
        let body = serde_json::to_vec(body).expect("a request is always valid JSON");
        let request = self.agent.post(self.url(path)).content_type("application/json");
        self.answer(self.signed(request).send(&body))
    }

    fn answer<T: DeserializeOwned>(
        &self,
        response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<T, Problem> {
        #[derive(Deserialize)]
        struct Refusal {
            error: String,
        }
        let offline = |_| Problem::Other("Couldn't reach the server. Sync tries again by itself.".into());
        let mut response = response.map_err(offline)?;
        let status = response.status().as_u16();
        let text = response.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(offline)?;
        match status {
            200 => serde_json::from_slice(&text)
                .map_err(|_| Problem::Other("The server's answer wasn't in the expected form.".into())),
            401 if self.token.is_some() => Err(Problem::NotConnected),
            _ => Err(Problem::Other(
                serde_json::from_slice::<Refusal>(&text)
                    .map_or_else(|_| format!("The server answered with an error ({status})."), |refusal| refusal.error),
            )),
        }
    }
}

impl Api for HttpApi {
    fn push(&self, notebooks: &[Change<Notebook>], entries: &[Change<Entry>]) -> Result<Pushed, Problem> {
        let notebooks: Vec<_> = notebooks.iter().map(Change::to_json).collect();
        let entries: Vec<_> = entries.iter().map(Change::to_json).collect();
        self.post("push", &json!({ "notebooks": notebooks, "entries": entries }))
    }

    fn pull(&self, since: i64) -> Result<Page, Problem> {
        self.answer(self.signed(self.agent.get(self.url("pull")).query("since", since.to_string())).call())
    }
}

/// Accepts the connector address too, which ends in /mcp. Plain http is only for a server on this same PC.
pub fn server_address(input: &str) -> Option<String> {
    let address = input.trim().trim_end_matches('/').trim_end_matches("/mcp").trim_end_matches('/');
    let valid = regex::Regex::new(r"^(https://[A-Za-z0-9.-]+|http://127\.0\.0\.1)(:[0-9]+)?$").unwrap();
    valid.is_match(address).then(|| address.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_secure_server_addresses() {
        assert_eq!(server_address(" https://diary.example.dev/mcp "), Some("https://diary.example.dev".into()));
        assert_eq!(server_address("https://diary.example.dev/"), Some("https://diary.example.dev".into()));
        for bad in ["http://diary.example.dev", "https://diary.example.dev/other", "https://user@diary.example.dev", ""] {
            assert_eq!(server_address(bad), None, "{bad}");
        }
    }
}

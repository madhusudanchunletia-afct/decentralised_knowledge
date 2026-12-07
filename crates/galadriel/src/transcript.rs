//! The neutral message format. Every chat source (Google Chat, an export
//! file, IRC, a simulation) is converted to this, and nothing downstream
//! knows where the messages came from.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Msg {
    pub id: String,
    /// RFC 3339 timestamp. These sort correctly as text when all are in UTC.
    pub ts: String,
    /// Display name of the sender.
    pub author: String,
    /// The platform's stable id for the sender, where it has one. Approval
    /// is tied to this, because display names can be changed or copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    #[serde(default)]
    pub thread: Option<String>,
    pub text: String,
    #[serde(default)]
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcript {
    pub source: String,
    pub space: String,
    pub messages: Vec<Msg>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("reading {0}: {1}")]
    Io(String, std::io::Error),
    #[error("parsing {0}: {1}")]
    Json(String, serde_json::Error),
    #[error("invalid transcript: {0}")]
    Invalid(String),
}

impl Transcript {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let name = path.display().to_string();
        let raw = std::fs::read_to_string(path).map_err(|e| Error::Io(name.clone(), e))?;
        let t: Transcript = serde_json::from_str(&raw).map_err(|e| Error::Json(name, e))?;
        t.validate()?;
        Ok(t)
    }

    pub fn validate(&self) -> Result<(), Error> {
        let mut seen = HashSet::new();
        for m in &self.messages {
            if m.id.is_empty() || !seen.insert(m.id.as_str()) {
                return Err(Error::Invalid(format!("missing or duplicate message id {:?}", m.id)));
            }
        }
        Ok(())
    }

    pub fn by_id(&self) -> HashMap<&str, &Msg> {
        self.messages.iter().map(|m| (m.id.as_str(), m)).collect()
    }

    /// One line per message, as shown to the drafting model.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for m in &self.messages {
            let when = m.ts.get(..16).unwrap_or(&m.ts).replace('T', " ");
            out.push_str(&format!("[{}] {} {}", m.id, when, m.author));
            if let Some(t) = &m.thread {
                out.push_str(&format!(" (thread {t})"));
            }
            out.push_str(": ");
            out.push_str(&m.text.replace('\n', " "));
            for l in &m.links {
                out.push_str(&format!(" {{file: {} <{}>}}", l.title, l.url));
            }
            out.push('\n');
        }
        out
    }
}

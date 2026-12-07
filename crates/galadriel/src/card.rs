//! Cards: the unit of knowledge Galadriel proposes and people approve.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A question the chat has settled.
    Answer,
    /// Where a file lives.
    File,
}

/// A card as the model proposes it. The model supplies no names and no
/// dates: those are derived from the cited messages during grounding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposed {
    pub kind: Kind,
    pub question: String,
    pub answer: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sources: Vec<String>,
}

/// A question the chat asked and never answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub question: String,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    #[serde(default)]
    pub cards: Vec<Proposed>,
    #[serde(default)]
    pub gaps: Vec<Gap>,
}

/// Someone quoted in a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// Stable id on the chat platform, or the display name where there is none.
    pub id: String,
    pub name: String,
}

/// A card whose every claim of provenance has been checked against the
/// transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub kind: Kind,
    pub question: String,
    pub answer: String,
    pub url: Option<String>,
    /// Ids of the messages the card is drawn from.
    pub sources: Vec<String>,
    /// Authors of those messages: the people who must approve the card.
    pub people: Vec<Person>,
    /// Timestamp of the newest source message.
    pub as_of: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub cards: Vec<Card>,
    pub gaps: Vec<Gap>,
    /// Proposed cards that failed grounding, with the reason.
    #[serde(default)]
    pub dropped: Vec<Dropped>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub question: String,
    pub reason: String,
}

//! Where cards live and how they become approved.
//!
//! A card is approved only when every person it quotes has approved it, and
//! one rejection is enough to reject it. No chat messages are stored: only
//! cards, the ids of the messages they cite, and per-space bookkeeping.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::card::{Card, Gap, Kind, Person};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Draft,
    Approved,
    Rejected,
    /// Was approved, then replaced by a newer card.
    Replaced,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Approved => "approved",
            Status::Rejected => "rejected",
            Status::Replaced => "replaced",
        }
    }

    fn parse(s: &str) -> Status {
        match s {
            "approved" => Status::Approved,
            "rejected" => Status::Rejected,
            "replaced" => Status::Replaced,
            _ => Status::Draft,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("no card with id {0}")]
    NoSuchCard(i64),
    #[error("only the people quoted in card {0} can decide on it")]
    NotQuoted(i64),
    #[error("card {0} is already {1}")]
    Closed(i64, &'static str),
}

/// A card as stored, with who has decided what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCard {
    pub id: i64,
    pub space: String,
    pub card: Card,
    pub status: Status,
    pub replaces: Option<i64>,
    /// The chat message the card was posted as, once posted.
    pub posted_as: Option<String>,
    /// Quoted people who have not decided yet.
    pub waiting_on: Vec<Person>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS cards (
    id        INTEGER PRIMARY KEY,
    space     TEXT NOT NULL,
    kind      TEXT NOT NULL,
    question  TEXT NOT NULL,
    answer    TEXT NOT NULL,
    url       TEXT,
    as_of     TEXT NOT NULL,
    status    TEXT NOT NULL DEFAULT 'draft',
    replaces  INTEGER REFERENCES cards (id),
    posted_as TEXT
);
CREATE INDEX IF NOT EXISTS cards_by_space ON cards (space, status);
CREATE TABLE IF NOT EXISTS card_sources (
    card_id INTEGER NOT NULL REFERENCES cards (id) ON DELETE CASCADE,
    msg_id  TEXT NOT NULL,
    PRIMARY KEY (card_id, msg_id)
);
CREATE TABLE IF NOT EXISTS card_people (
    card_id   INTEGER NOT NULL REFERENCES cards (id) ON DELETE CASCADE,
    person_id TEXT NOT NULL,
    name      TEXT NOT NULL,
    decision  TEXT,
    PRIMARY KEY (card_id, person_id)
);
CREATE TABLE IF NOT EXISTS spaces (
    space  TEXT PRIMARY KEY,
    name   TEXT NOT NULL DEFAULT '',
    active INTEGER NOT NULL DEFAULT 1,
    -- When the app was (last) added. Nothing older is ever read.
    added  TEXT,
    -- Timestamp of the newest message already considered for drafting.
    cursor TEXT
);
CREATE TABLE IF NOT EXISTS optouts (
    space     TEXT NOT NULL,
    person_id TEXT NOT NULL,
    PRIMARY KEY (space, person_id)
);
CREATE TABLE IF NOT EXISTS gaps (
    id       INTEGER PRIMARY KEY,
    space    TEXT NOT NULL,
    question TEXT NOT NULL,
    msg_id   TEXT NOT NULL,
    UNIQUE (space, msg_id)
);
"#;

pub struct CardStore {
    conn: Connection,
}

impl CardStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, Error> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.execute_batch(SCHEMA)?;
        Ok(CardStore { conn })
    }

    // --- spaces -----------------------------------------------------------

    /// The app was added to a space at `now`. Reading starts from this
    /// moment, including when a space removes the app and adds it again.
    pub fn activate(&self, space: &str, name: &str, now: &str) -> Result<(), Error> {
        if self.is_active(space)? {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO spaces (space, name, active, added, cursor) VALUES (?1, ?2, 1, ?3, ?3)
             ON CONFLICT (space) DO UPDATE SET active = 1, added = ?3, cursor = ?3,
                 name = CASE WHEN ?2 = '' THEN name ELSE ?2 END",
            params![space, name, now],
        )?;
        Ok(())
    }

    pub fn deactivate(&self, space: &str) -> Result<(), Error> {
        self.conn.execute("UPDATE spaces SET active = 0 WHERE space = ?1", [space])?;
        Ok(())
    }

    pub fn added_at(&self, space: &str) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .query_row("SELECT added FROM spaces WHERE space = ?1", [space], |r| r.get(0))
            .optional()?
            .flatten())
    }

    pub fn active_spaces(&self) -> Result<Vec<String>, Error> {
        let mut stmt = self.conn.prepare("SELECT space FROM spaces WHERE active ORDER BY space")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn is_active(&self, space: &str) -> Result<bool, Error> {
        Ok(self
            .conn
            .query_row("SELECT active FROM spaces WHERE space = ?1", [space], |r| r.get(0))
            .optional()?
            .unwrap_or(false))
    }

    pub fn cursor(&self, space: &str) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .query_row("SELECT cursor FROM spaces WHERE space = ?1", [space], |r| r.get(0))
            .optional()?
            .flatten())
    }

    pub fn set_cursor(&self, space: &str, cursor: &str) -> Result<(), Error> {
        self.conn
            .execute("UPDATE spaces SET cursor = ?2 WHERE space = ?1", params![space, cursor])?;
        Ok(())
    }

    // --- opt-out ----------------------------------------------------------

    pub fn set_opted_out(&self, space: &str, person_id: &str, out: bool) -> Result<(), Error> {
        if out {
            self.conn.execute(
                "INSERT OR IGNORE INTO optouts (space, person_id) VALUES (?1, ?2)",
                params![space, person_id],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM optouts WHERE space = ?1 AND person_id = ?2",
                params![space, person_id],
            )?;
        }
        Ok(())
    }

    pub fn opted_out(&self, space: &str) -> Result<HashSet<String>, Error> {
        let mut stmt = self.conn.prepare("SELECT person_id FROM optouts WHERE space = ?1")?;
        let rows = stmt.query_map([space], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- cards ------------------------------------------------------------

    /// Store a drafted card. `replaces` names an approved card this one
    /// would supersede once it is approved itself.
    pub fn add(&mut self, space: &str, card: &Card, replaces: Option<i64>) -> Result<i64, Error> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO cards (space, kind, question, answer, url, as_of, replaces)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                space,
                match card.kind {
                    Kind::Answer => "answer",
                    Kind::File => "file",
                },
                card.question,
                card.answer,
                card.url,
                card.as_of,
                replaces
            ],
        )?;
        let id = tx.last_insert_rowid();
        for s in &card.sources {
            tx.execute("INSERT OR IGNORE INTO card_sources VALUES (?1, ?2)", params![id, s])?;
        }
        for p in &card.people {
            tx.execute(
                "INSERT OR IGNORE INTO card_people VALUES (?1, ?2, ?3, NULL)",
                params![id, p.id, p.name],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn get(&self, id: i64) -> Result<StoredCard, Error> {
        let row = self
            .conn
            .query_row(
                "SELECT space, kind, question, answer, url, as_of, status, replaces, posted_as
                 FROM cards WHERE id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<i64>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                    ))
                },
            )
            .optional()?
            .ok_or(Error::NoSuchCard(id))?;

        let sources = self
            .conn
            .prepare("SELECT msg_id FROM card_sources WHERE card_id = ?1 ORDER BY msg_id")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        let mut people = Vec::new();
        let mut waiting_on = Vec::new();
        let mut stmt = self.conn.prepare(
            "SELECT person_id, name, decision FROM card_people WHERE card_id = ?1 ORDER BY name",
        )?;
        let mut rows = stmt.query([id])?;
        while let Some(r) = rows.next()? {
            let p = Person { id: r.get(0)?, name: r.get(1)? };
            if r.get::<_, Option<String>>(2)?.is_none() {
                waiting_on.push(p.clone());
            }
            people.push(p);
        }

        Ok(StoredCard {
            id,
            space: row.0,
            card: Card {
                kind: if row.1 == "file" { Kind::File } else { Kind::Answer },
                question: row.2,
                answer: row.3,
                url: row.4,
                sources,
                people,
                as_of: row.5,
            },
            status: Status::parse(&row.6),
            replaces: row.7,
            posted_as: row.8,
            waiting_on,
        })
    }

    pub fn status(&self, id: i64) -> Result<Status, Error> {
        self.conn
            .query_row("SELECT status FROM cards WHERE id = ?1", [id], |r| r.get::<_, String>(0))
            .optional()?
            .map(|s| Status::parse(&s))
            .ok_or(Error::NoSuchCard(id))
    }

    pub fn set_posted(&self, id: i64, message: &str) -> Result<(), Error> {
        self.conn
            .execute("UPDATE cards SET posted_as = ?2 WHERE id = ?1", params![id, message])?;
        Ok(())
    }

    /// Draft cards not yet shown to the space, oldest first.
    pub fn unposted(&self, space: &str) -> Result<Vec<i64>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM cards WHERE space = ?1 AND status = 'draft' AND posted_as IS NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([space], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest card in a space, of any of the given statuses, that cites
    /// at least one of these messages. Shared sources mean the same topic.
    pub fn overlapping(
        &self,
        space: &str,
        sources: &[String],
        statuses: &[Status],
    ) -> Result<Option<i64>, Error> {
        let mut best: Option<i64> = None;
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.id, c.status FROM cards c JOIN card_sources s ON s.card_id = c.id
             WHERE c.space = ?1 AND s.msg_id = ?2",
        )?;
        for src in sources {
            let mut rows = stmt.query(params![space, src])?;
            while let Some(r) = rows.next()? {
                let (id, status): (i64, String) = (r.get(0)?, r.get(1)?);
                if statuses.contains(&Status::parse(&status)) && best.is_none_or(|b| id > b) {
                    best = Some(id);
                }
            }
        }
        Ok(best)
    }

    /// Record one quoted person's approval or rejection.
    pub fn decide(&mut self, id: i64, person_id: &str, approve: bool) -> Result<Status, Error> {
        self.open_card(id)?;
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE card_people SET decision = ?3 WHERE card_id = ?1 AND person_id = ?2",
            params![id, person_id, if approve { "approve" } else { "reject" }],
        )?;
        if n == 0 {
            return Err(Error::NotQuoted(id));
        }
        let status = settle(&tx, id)?;
        tx.commit()?;
        Ok(status)
    }

    /// A quoted person rewrites the answer. Their approval is recorded and
    /// everyone else's is cleared, since they approved different words.
    pub fn edit(&mut self, id: i64, person_id: &str, answer: &str) -> Result<Status, Error> {
        self.open_card(id)?;
        let tx = self.conn.transaction()?;
        let quoted = tx.execute(
            "UPDATE card_people SET decision = 'approve' WHERE card_id = ?1 AND person_id = ?2",
            params![id, person_id],
        )?;
        if quoted == 0 {
            return Err(Error::NotQuoted(id));
        }
        tx.execute(
            "UPDATE card_people SET decision = NULL WHERE card_id = ?1 AND person_id <> ?2",
            params![id, person_id],
        )?;
        tx.execute("UPDATE cards SET answer = ?2 WHERE id = ?1", params![id, answer])?;
        let status = settle(&tx, id)?;
        tx.commit()?;
        Ok(status)
    }

    /// Reject every pending draft that quotes this person, e.g. when they
    /// opt out. Returns the cards affected.
    pub fn reject_drafts_quoting(&mut self, space: &str, person_id: &str) -> Result<Vec<i64>, Error> {
        let ids: Vec<i64> = self
            .conn
            .prepare(
                "SELECT c.id FROM cards c JOIN card_people p ON p.card_id = c.id
                 WHERE c.space = ?1 AND c.status = 'draft' AND p.person_id = ?2",
            )?
            .query_map(params![space, person_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in &ids {
            self.decide(*id, person_id, false)?;
        }
        Ok(ids)
    }

    /// Approved cards for a space: the only ones ever shown as knowledge.
    pub fn approved(&self, space: &str) -> Result<Vec<StoredCard>, Error> {
        let ids: Vec<i64> = self
            .conn
            .prepare("SELECT id FROM cards WHERE space = ?1 AND status = 'approved' ORDER BY id")?
            .query_map([space], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter().map(|id| self.get(id)).collect()
    }

    /// Approved cards that best match a question, best first.
    pub fn search(&self, space: &str, query: &str, limit: usize) -> Result<Vec<StoredCard>, Error> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| t.len() > 2 && !STOPWORDS.contains(t))
            .map(String::from)
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut scored: Vec<(usize, StoredCard)> = self
            .approved(space)?
            .into_iter()
            .filter_map(|c| {
                let hay = format!("{} {}", c.card.question, c.card.answer).to_lowercase();
                // A term in the question counts double: it is what the card is about.
                let q = c.card.question.to_lowercase();
                let score: usize = terms
                    .iter()
                    .map(|t| usize::from(hay.contains(t)) + usize::from(q.contains(t)))
                    .sum();
                (score > 0).then_some((score, c))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.card.as_of.cmp(&a.1.card.as_of)));
        Ok(scored.into_iter().take(limit).map(|(_, c)| c).collect())
    }

    // --- gaps -------------------------------------------------------------

    pub fn add_gap(&self, space: &str, gap: &Gap) -> Result<(), Error> {
        if let Some(msg) = gap.sources.first() {
            self.conn.execute(
                "INSERT OR IGNORE INTO gaps (space, question, msg_id) VALUES (?1, ?2, ?3)",
                params![space, gap.question, msg],
            )?;
        }
        Ok(())
    }

    pub fn gaps(&self, space: &str) -> Result<Vec<String>, Error> {
        let mut stmt =
            self.conn.prepare("SELECT question FROM gaps WHERE space = ?1 ORDER BY id")?;
        let rows = stmt.query_map([space], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn open_card(&self, id: i64) -> Result<(), Error> {
        match self.status(id)? {
            Status::Draft => Ok(()),
            closed => Err(Error::Closed(id, closed.as_str())),
        }
    }
}

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "are", "was", "what", "when", "where", "who", "how", "which", "does",
    "did", "can", "our", "you", "this", "that", "with", "from", "have", "has", "there", "any",
];

/// Recompute a card's status from its people's decisions.
fn settle(tx: &rusqlite::Transaction<'_>, id: i64) -> Result<Status, Error> {
    let (rejected, pending): (i64, i64) = tx.query_row(
        "SELECT coalesce(sum(decision = 'reject'), 0), coalesce(sum(decision IS NULL), 0)
         FROM card_people WHERE card_id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let status = if rejected > 0 {
        Status::Rejected
    } else if pending == 0 {
        Status::Approved
    } else {
        Status::Draft
    };
    tx.execute("UPDATE cards SET status = ?2 WHERE id = ?1", params![id, status.as_str()])?;
    match status {
        // The card it supersedes stays in history but is no longer current.
        Status::Approved => {
            tx.execute(
                "UPDATE cards SET status = 'replaced'
                 WHERE status = 'approved' AND id = (SELECT replaces FROM cards WHERE id = ?1)",
                [id],
            )?;
        }
        // A rejected card's words are not kept. The row and its sources
        // remain so the same messages are not drafted again.
        Status::Rejected => {
            tx.execute(
                "UPDATE cards SET question = '', answer = '', url = NULL WHERE id = ?1",
                [id],
            )?;
        }
        _ => {}
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> Person {
        Person { id: format!("users/{}", name.to_lowercase()), name: name.into() }
    }

    fn card(q: &str, answer: &str, people: &[&str], sources: &[&str]) -> Card {
        Card {
            kind: Kind::Answer,
            question: q.into(),
            answer: answer.into(),
            url: None,
            sources: sources.iter().map(|s| s.to_string()).collect(),
            people: people.iter().map(|p| person(p)).collect(),
            as_of: "2026-03-03T10:00:00.000Z".into(),
        }
    }

    fn deadline(answer: &str, people: &[&str]) -> Card {
        card("When is the deadline?", answer, people, &["m1", "m2"])
    }

    #[test]
    fn needs_everyone_quoted() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &deadline("21 March", &["Asha", "Ben"]), None).unwrap();
        assert_eq!(s.status(id).unwrap(), Status::Draft);
        assert!(s.approved("ops").unwrap().is_empty());

        assert_eq!(s.decide(id, "users/asha", true).unwrap(), Status::Draft);
        assert_eq!(s.get(id).unwrap().waiting_on, [person("Ben")]);
        // A display name is not an identity.
        assert!(matches!(s.decide(id, "Ben", true), Err(Error::NotQuoted(_))));
        assert!(matches!(s.decide(id, "users/mallory", true), Err(Error::NotQuoted(_))));
        assert_eq!(s.decide(id, "users/ben", true).unwrap(), Status::Approved);
        assert_eq!(s.approved("ops").unwrap().len(), 1);
        assert!(s.approved("other").unwrap().is_empty());
        assert!(matches!(s.decide(id, "users/ben", false), Err(Error::Closed(..))));
    }

    #[test]
    fn one_rejection_is_enough_and_the_words_are_dropped() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &deadline("21 March", &["Asha", "Ben"]), None).unwrap();
        s.decide(id, "users/asha", true).unwrap();
        assert_eq!(s.decide(id, "users/ben", false).unwrap(), Status::Rejected);
        assert!(s.approved("ops").unwrap().is_empty());
        let kept = s.get(id).unwrap();
        assert_eq!((kept.card.question.as_str(), kept.card.answer.as_str()), ("", ""));
        assert_eq!(kept.card.sources, ["m1", "m2"], "sources stay so it is not redrafted");
    }

    #[test]
    fn editing_clears_other_approvals() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &deadline("21 March", &["Asha", "Ben"]), None).unwrap();
        s.decide(id, "users/asha", true).unwrap();
        assert_eq!(s.edit(id, "users/ben", "21 March, 5pm").unwrap(), Status::Draft);
        assert_eq!(s.get(id).unwrap().waiting_on, [person("Asha")]);
        assert_eq!(s.decide(id, "users/asha", true).unwrap(), Status::Approved);
        assert_eq!(s.approved("ops").unwrap()[0].card.answer, "21 March, 5pm");
    }

    #[test]
    fn a_newer_card_replaces_the_old_one_only_once_approved() {
        let mut s = CardStore::open_in_memory().unwrap();
        let old = s.add("ops", &deadline("14 March", &["Asha"]), None).unwrap();
        s.decide(old, "users/asha", true).unwrap();
        let new = s.add("ops", &deadline("21 March", &["Ben"]), Some(old)).unwrap();
        assert_eq!(s.status(old).unwrap(), Status::Approved, "still current while new is a draft");
        s.decide(new, "users/ben", true).unwrap();
        assert_eq!(s.status(old).unwrap(), Status::Replaced);
        let current = s.approved("ops").unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].card.answer, "21 March");
    }

    #[test]
    fn overlap_search_and_bookkeeping() {
        let mut s = CardStore::open_in_memory().unwrap();
        let a = s.add("ops", &deadline("21 March", &["Asha"]), None).unwrap();
        let b = s
            .add("ops", &card("Where is the fuel form?", "Tab 2 of the vehicle schedule", &["Ben"], &["m9"]), None)
            .unwrap();
        let src = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(s.overlapping("ops", &src(&["m2", "m7"]), &[Status::Draft]).unwrap(), Some(a));
        assert_eq!(s.overlapping("ops", &src(&["m2"]), &[Status::Approved]).unwrap(), None);
        assert_eq!(s.overlapping("other", &src(&["m2"]), &[Status::Draft]).unwrap(), None);

        assert_eq!(s.unposted("ops").unwrap(), [a, b]);
        s.set_posted(a, "spaces/x/messages/1").unwrap();
        assert_eq!(s.unposted("ops").unwrap(), [b]);

        assert!(s.search("ops", "fuel form", 3).unwrap().is_empty(), "drafts are not knowledge");
        s.decide(a, "users/asha", true).unwrap();
        s.decide(b, "users/ben", true).unwrap();
        let hits = s.search("ops", "where is the fuel form?", 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, b);
        assert!(s.search("ops", "the and for", 3).unwrap().is_empty());

        s.activate("ops", "Ops", "2026-03-01T00:00:00.000Z").unwrap();
        assert!(s.is_active("ops").unwrap());
        assert_eq!(s.cursor("ops").unwrap().as_deref(), Some("2026-03-01T00:00:00.000Z"));
        s.set_cursor("ops", "2026-03-03T10:00:00.000Z").unwrap();
        s.activate("ops", "Ops", "2026-03-04T00:00:00.000Z").unwrap();
        assert_eq!(s.added_at("ops").unwrap().as_deref(), Some("2026-03-01T00:00:00.000Z"), "already in");
        s.deactivate("ops").unwrap();
        assert!(!s.is_active("ops").unwrap());
        assert!(s.active_spaces().unwrap().is_empty());
        // Added again later: the time in between is never read.
        s.activate("ops", "", "2026-03-09T00:00:00.000Z").unwrap();
        assert_eq!(s.cursor("ops").unwrap().as_deref(), Some("2026-03-09T00:00:00.000Z"));
        assert_eq!(s.added_at("ops").unwrap().as_deref(), Some("2026-03-09T00:00:00.000Z"));
    }

    #[test]
    fn opting_out_rejects_pending_drafts() {
        let mut s = CardStore::open_in_memory().unwrap();
        let pending = s.add("ops", &deadline("21 March", &["Asha", "Ben"]), None).unwrap();
        let done = s.add("ops", &card("q", "a", &["Ben"], &["m5"]), None).unwrap();
        s.decide(done, "users/ben", true).unwrap();
        s.set_opted_out("ops", "users/ben", true).unwrap();
        assert_eq!(s.reject_drafts_quoting("ops", "users/ben").unwrap(), [pending]);
        assert_eq!(s.status(pending).unwrap(), Status::Rejected);
        assert_eq!(s.status(done).unwrap(), Status::Approved, "what they approved stays");
        assert!(s.opted_out("ops").unwrap().contains("users/ben"));
        s.set_opted_out("ops", "users/ben", false).unwrap();
        assert!(s.opted_out("ops").unwrap().is_empty());
    }
}

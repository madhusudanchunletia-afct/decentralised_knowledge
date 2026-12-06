//! Where cards live and how they become approved.
//!
//! A card is approved only when every person it quotes has approved it, and
//! one rejection is enough to reject it.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::card::{Card, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Draft,
    Approved,
    Rejected,
    /// Was approved, then replaced by a newer card.
    Replaced,
}

impl Status {
    fn as_str(self) -> &'static str {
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
    #[error("{0} is not quoted in card {1}, so cannot decide on it")]
    NotQuoted(String, i64),
    #[error("card {0} is {1} and can no longer be changed")]
    Closed(i64, &'static str),
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS cards (
    id       INTEGER PRIMARY KEY,
    space    TEXT NOT NULL,
    kind     TEXT NOT NULL,
    question TEXT NOT NULL,
    answer   TEXT NOT NULL,
    url      TEXT,
    as_of    TEXT NOT NULL,
    status   TEXT NOT NULL DEFAULT 'draft',
    replaces INTEGER REFERENCES cards (id)
);
CREATE TABLE IF NOT EXISTS card_sources (
    card_id INTEGER NOT NULL REFERENCES cards (id) ON DELETE CASCADE,
    msg_id  TEXT NOT NULL,
    PRIMARY KEY (card_id, msg_id)
);
CREATE TABLE IF NOT EXISTS card_people (
    card_id  INTEGER NOT NULL REFERENCES cards (id) ON DELETE CASCADE,
    person   TEXT NOT NULL,
    decision TEXT,
    PRIMARY KEY (card_id, person)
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
        conn.execute_batch(SCHEMA)?;
        Ok(CardStore { conn })
    }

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
            tx.execute("INSERT OR IGNORE INTO card_people VALUES (?1, ?2, NULL)", params![id, p])?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn status(&self, id: i64) -> Result<Status, Error> {
        self.conn
            .query_row("SELECT status FROM cards WHERE id = ?1", [id], |r| r.get::<_, String>(0))
            .optional()?
            .map(|s| Status::parse(&s))
            .ok_or(Error::NoSuchCard(id))
    }

    /// Record one quoted person's approval or rejection.
    pub fn decide(&mut self, id: i64, person: &str, approve: bool) -> Result<Status, Error> {
        self.open_card(id)?;
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE card_people SET decision = ?3 WHERE card_id = ?1 AND person = ?2",
            params![id, person, if approve { "approve" } else { "reject" }],
        )?;
        if n == 0 {
            return Err(Error::NotQuoted(person.to_string(), id));
        }
        let status = settle(&tx, id)?;
        tx.commit()?;
        Ok(status)
    }

    /// A quoted person rewrites the answer. Their approval is recorded and
    /// everyone else's is cleared, since they approved different words.
    pub fn edit(&mut self, id: i64, person: &str, answer: &str) -> Result<Status, Error> {
        self.open_card(id)?;
        let tx = self.conn.transaction()?;
        let quoted = tx.execute(
            "UPDATE card_people SET decision = 'approve' WHERE card_id = ?1 AND person = ?2",
            params![id, person],
        )?;
        if quoted == 0 {
            return Err(Error::NotQuoted(person.to_string(), id));
        }
        tx.execute(
            "UPDATE card_people SET decision = NULL WHERE card_id = ?1 AND person <> ?2",
            params![id, person],
        )?;
        tx.execute("UPDATE cards SET answer = ?2 WHERE id = ?1", params![id, answer])?;
        let status = settle(&tx, id)?;
        tx.commit()?;
        Ok(status)
    }

    /// People who have not yet decided on a card.
    pub fn waiting_on(&self, id: i64) -> Result<Vec<String>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT person FROM card_people WHERE card_id = ?1 AND decision IS NULL ORDER BY person",
        )?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Approved cards for a space: the only ones ever shown as knowledge.
    pub fn approved(&self, space: &str) -> Result<Vec<(i64, String, String)>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, question, answer FROM cards WHERE space = ?1 AND status = 'approved' ORDER BY id",
        )?;
        let rows = stmt.query_map([space], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn open_card(&self, id: i64) -> Result<(), Error> {
        match self.status(id)? {
            Status::Draft => Ok(()),
            closed => Err(Error::Closed(id, closed.as_str())),
        }
    }
}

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
    if status == Status::Approved {
        // The card it supersedes stays in history but is no longer current.
        tx.execute(
            "UPDATE cards SET status = 'replaced'
             WHERE status = 'approved' AND id = (SELECT replaces FROM cards WHERE id = ?1)",
            [id],
        )?;
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(answer: &str, people: &[&str]) -> Card {
        Card {
            kind: Kind::Answer,
            question: "When is the deadline?".into(),
            answer: answer.into(),
            url: None,
            sources: vec!["m1".into(), "m2".into()],
            people: people.iter().map(|p| p.to_string()).collect(),
            as_of: "2026-03-03T10:00:00Z".into(),
        }
    }

    #[test]
    fn needs_everyone_quoted() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &card("21 March", &["Asha", "Ben"]), None).unwrap();
        assert_eq!(s.status(id).unwrap(), Status::Draft);
        assert!(s.approved("ops").unwrap().is_empty());

        assert_eq!(s.decide(id, "Asha", true).unwrap(), Status::Draft);
        assert_eq!(s.waiting_on(id).unwrap(), ["Ben"]);
        assert!(matches!(s.decide(id, "Mallory", true), Err(Error::NotQuoted(..))));
        assert_eq!(s.decide(id, "Ben", true).unwrap(), Status::Approved);
        assert_eq!(s.approved("ops").unwrap().len(), 1);
        assert!(s.approved("other").unwrap().is_empty());
        assert!(matches!(s.decide(id, "Ben", false), Err(Error::Closed(..))));
    }

    #[test]
    fn one_rejection_is_enough() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &card("21 March", &["Asha", "Ben"]), None).unwrap();
        s.decide(id, "Asha", true).unwrap();
        assert_eq!(s.decide(id, "Ben", false).unwrap(), Status::Rejected);
        assert!(s.approved("ops").unwrap().is_empty());
    }

    #[test]
    fn editing_clears_other_approvals() {
        let mut s = CardStore::open_in_memory().unwrap();
        let id = s.add("ops", &card("21 March", &["Asha", "Ben"]), None).unwrap();
        s.decide(id, "Asha", true).unwrap();
        assert_eq!(s.edit(id, "Ben", "21 March, 5pm").unwrap(), Status::Draft);
        assert_eq!(s.waiting_on(id).unwrap(), ["Asha"]);
        assert_eq!(s.decide(id, "Asha", true).unwrap(), Status::Approved);
        assert_eq!(s.approved("ops").unwrap()[0].2, "21 March, 5pm");
    }

    #[test]
    fn a_newer_card_replaces_the_old_one_only_once_approved() {
        let mut s = CardStore::open_in_memory().unwrap();
        let old = s.add("ops", &card("14 March", &["Asha"]), None).unwrap();
        s.decide(old, "Asha", true).unwrap();
        let new = s.add("ops", &card("21 March", &["Ben"]), Some(old)).unwrap();
        assert_eq!(s.status(old).unwrap(), Status::Approved, "still current while new is a draft");
        s.decide(new, "Ben", true).unwrap();
        assert_eq!(s.status(old).unwrap(), Status::Replaced);
        let current = s.approved("ops").unwrap();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].2, "21 March");
    }
}

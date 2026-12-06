//! SQLite-backed message store with full-text search.
//!
//! The search index is an FTS5 external-content table maintained by triggers,
//! so a row deleted from `messages` cannot survive in the index.

use std::io::Write;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::consent::Identity;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Message,
    Action,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Message => "message",
            Kind::Action => "action",
        }
    }
}

/// One original message with everything needed to trace it to its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub network: String,
    pub channel: String,
    /// The network's own message id where it provides one.
    pub msgid: String,
    /// Milliseconds since the Unix epoch, from the server where available.
    pub ts_ms: i64,
    pub nick: String,
    pub account: Option<String>,
    pub kind: Kind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub id: i64,
    #[serde(flatten)]
    pub message: ChatMessage,
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub stored: Stored,
    /// The matching part of the message.
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    pub network: String,
    pub channel: String,
    pub messages: i64,
    pub oldest_ms: i64,
    pub newest_ms: i64,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS messages (
    id      INTEGER PRIMARY KEY,
    network TEXT NOT NULL,
    channel TEXT NOT NULL,
    msgid   TEXT NOT NULL,
    ts_ms   INTEGER NOT NULL,
    nick    TEXT NOT NULL,
    account TEXT,
    kind    TEXT NOT NULL,
    text    TEXT NOT NULL,
    UNIQUE (network, msgid)
);
CREATE INDEX IF NOT EXISTS messages_by_channel ON messages (network, channel, ts_ms, id);
CREATE INDEX IF NOT EXISTS messages_by_account ON messages (network, account);

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5 (
    text, content = 'messages', content_rowid = 'id', tokenize = 'porter unicode61'
);
CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts (messages_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;

CREATE TABLE IF NOT EXISTS optouts (
    network  TEXT NOT NULL,
    identity TEXT NOT NULL,
    ts_ms    INTEGER NOT NULL,
    PRIMARY KEY (network, identity)
);
CREATE TABLE IF NOT EXISTS informed (
    network  TEXT NOT NULL,
    channel  TEXT NOT NULL,
    identity TEXT NOT NULL,
    ts_ms    INTEGER NOT NULL,
    PRIMARY KEY (network, channel, identity)
);
-- What was removed and why, without any of the removed content.
CREATE TABLE IF NOT EXISTS audit (
    id      INTEGER PRIMARY KEY,
    ts_ms   INTEGER NOT NULL,
    action  TEXT NOT NULL,
    network TEXT NOT NULL,
    channel TEXT,
    count   INTEGER NOT NULL
);
"#;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // Overwrite deleted content on disk instead of leaving it in free pages.
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        // Same for the search index: remove deleted terms, not just mark them.
        conn.execute(
            "INSERT INTO messages_fts (messages_fts, rank) VALUES ('secure-delete', 1)",
            [],
        )?;
        Ok(Store { conn })
    }

    /// Store a message. Returns false if this msgid was already stored.
    pub fn insert(&self, m: &ChatMessage) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO messages (network, channel, msgid, ts_ms, nick, account, kind, text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![m.network, m.channel, m.msgid, m.ts_ms, m.nick, m.account, m.kind.as_str(), m.text],
        )?;
        Ok(n > 0)
    }

    /// Remove one message, e.g. after the network redacts it.
    pub fn delete_by_msgid(&self, network: &str, msgid: &str, now_ms: i64) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM messages WHERE network = ?1 AND msgid = ?2",
            params![network, msgid],
        )?;
        self.audit("redact", network, None, n, now_ms)?;
        Ok(n)
    }

    /// Delete everything stored for one identity on a network.
    pub fn forget(&self, network: &str, who: &Identity, now_ms: i64) -> Result<usize> {
        let n = match who {
            Identity::Account(a) => self.conn.execute(
                "DELETE FROM messages WHERE network = ?1 AND lower(account) = ?2",
                params![network, a],
            )?,
            Identity::Nick(nick) => self.conn.execute(
                "DELETE FROM messages WHERE network = ?1 AND account IS NULL AND lower(nick) = ?2",
                params![network, nick],
            )?,
        };
        self.audit("forget", network, None, n, now_ms)?;
        Ok(n)
    }

    pub fn count_for(&self, network: &str, who: &Identity) -> Result<i64> {
        let sql = match who {
            Identity::Account(_) => {
                "SELECT count(*) FROM messages WHERE network = ?1 AND lower(account) = ?2"
            }
            Identity::Nick(_) => {
                "SELECT count(*) FROM messages WHERE network = ?1 AND account IS NULL AND lower(nick) = ?2"
            }
        };
        let (Identity::Account(v) | Identity::Nick(v)) = who;
        Ok(self.conn.query_row(sql, params![network, v], |r| r.get(0))?)
    }

    pub fn set_opted_out(&self, network: &str, who: &Identity, out: bool, now_ms: i64) -> Result<()> {
        if out {
            self.conn.execute(
                "INSERT OR IGNORE INTO optouts (network, identity, ts_ms) VALUES (?1, ?2, ?3)",
                params![network, who.key(), now_ms],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM optouts WHERE network = ?1 AND identity = ?2",
                params![network, who.key()],
            )?;
        }
        Ok(())
    }

    pub fn is_opted_out(&self, network: &str, who: &Identity) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM optouts WHERE network = ?1 AND identity = ?2",
                params![network, who.key()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Record that `identity` has been told about indexing in `channel`.
    /// Returns true if they had not been told since `not_since_ms`.
    pub fn mark_informed(
        &self,
        network: &str,
        channel: &str,
        identity: &str,
        now_ms: i64,
        not_since_ms: i64,
    ) -> Result<bool> {
        let last: Option<i64> = self
            .conn
            .query_row(
                "SELECT ts_ms FROM informed WHERE network = ?1 AND channel = ?2 AND identity = ?3",
                params![network, channel, identity],
                |r| r.get(0),
            )
            .optional()?;
        if last.is_some_and(|t| t > not_since_ms) {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO informed (network, channel, identity, ts_ms) VALUES (?1, ?2, ?3, ?4)",
            params![network, channel, identity, now_ms],
        )?;
        Ok(true)
    }

    /// Apply a retention limit: delete a channel's messages older than `cutoff_ms`.
    pub fn purge_older_than(&self, network: &str, channel: &str, cutoff_ms: i64, now_ms: i64) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM messages WHERE network = ?1 AND channel = ?2 AND ts_ms < ?3",
            params![network, channel, cutoff_ms],
        )?;
        if n > 0 {
            self.audit("retention", network, Some(channel), n, now_ms)?;
        }
        Ok(n)
    }

    /// Delete everything stored for a channel, e.g. when a community withdraws.
    pub fn purge_channel(&self, network: &str, channel: &str, now_ms: i64) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM messages WHERE network = ?1 AND channel = ?2",
            params![network, channel],
        )?;
        self.conn.execute(
            "DELETE FROM informed WHERE network = ?1 AND channel = ?2",
            params![network, channel],
        )?;
        self.audit("purge-channel", network, Some(channel), n, now_ms)?;
        Ok(n)
    }

    /// Keyword search, best match first. All words must match; if nothing
    /// does, falls back to any word.
    pub fn search(&self, network: &str, channel: Option<&str>, query: &str, limit: usize) -> Result<Vec<Hit>> {
        let terms = terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let hits = self.match_fts(network, channel, &terms.join(" "), limit)?;
        if hits.is_empty() && terms.len() > 1 {
            return self.match_fts(network, channel, &terms.join(" OR "), limit);
        }
        Ok(hits)
    }

    fn match_fts(&self, network: &str, channel: Option<&str>, fts: &str, limit: usize) -> Result<Vec<Hit>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.id, m.network, m.channel, m.msgid, m.ts_ms, m.nick, m.account, m.kind, m.text,
                    snippet(messages_fts, 0, '', '', '…', 24)
             FROM messages_fts JOIN messages m ON m.id = messages_fts.rowid
             WHERE messages_fts MATCH ?1 AND m.network = ?2 AND (?3 IS NULL OR m.channel = ?3)
             ORDER BY bm25(messages_fts), m.ts_ms DESC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![fts, network, channel, limit as i64], |r| {
            Ok(Hit { stored: stored(r)?, snippet: r.get(9)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The messages around a stored one in its channel, oldest first,
    /// including the message itself.
    pub fn context(&self, id: i64, before: usize, after: usize) -> Result<Vec<Stored>> {
        const COLS: &str = "id, network, channel, msgid, ts_ms, nick, account, kind, text";
        let Some(centre) = self
            .conn
            .query_row(&format!("SELECT {COLS} FROM messages WHERE id = ?1"), [id], stored)
            .optional()?
        else {
            return Ok(Vec::new());
        };
        let m = &centre.message;
        let mut out: Vec<Stored> = self
            .conn
            .prepare_cached(&format!(
                "SELECT {COLS} FROM messages WHERE network = ?1 AND channel = ?2
                 AND (ts_ms, id) < (?3, ?4) ORDER BY ts_ms DESC, id DESC LIMIT ?5"
            ))?
            .query_map(params![m.network, m.channel, m.ts_ms, id, before as i64], stored)?
            .collect::<rusqlite::Result<_>>()?;
        out.reverse();
        let later: Vec<Stored> = self
            .conn
            .prepare_cached(&format!(
                "SELECT {COLS} FROM messages WHERE network = ?1 AND channel = ?2
                 AND (ts_ms, id) > (?3, ?4) ORDER BY ts_ms, id LIMIT ?5"
            ))?
            .query_map(params![m.network, m.channel, m.ts_ms, id, after as i64], stored)?
            .collect::<rusqlite::Result<_>>()?;
        out.push(centre);
        out.extend(later);
        Ok(out)
    }

    /// Write stored messages as JSON Lines, oldest first, so a community can
    /// take its history elsewhere. Returns the number written.
    pub fn export(&self, network: Option<&str>, channel: Option<&str>, mut out: impl Write) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT id, network, channel, msgid, ts_ms, nick, account, kind, text FROM messages
             WHERE (?1 IS NULL OR network = ?1) AND (?2 IS NULL OR channel = ?2)
             ORDER BY network, channel, ts_ms, id",
        )?;
        let mut rows = stmt.query(params![network, channel])?;
        let mut n = 0;
        while let Some(row) = rows.next()? {
            serde_json::to_writer(&mut out, &stored(row)?.message)?;
            out.write_all(b"\n")?;
            n += 1;
        }
        Ok(n)
    }

    pub fn stats(&self) -> Result<Vec<Stats>> {
        let mut stmt = self.conn.prepare(
            "SELECT network, channel, count(*), min(ts_ms), max(ts_ms) FROM messages
             GROUP BY network, channel ORDER BY network, channel",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Stats {
                network: r.get(0)?,
                channel: r.get(1)?,
                messages: r.get(2)?,
                oldest_ms: r.get(3)?,
                newest_ms: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn audit(&self, action: &str, network: &str, channel: Option<&str>, count: usize, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO audit (ts_ms, action, network, channel, count) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![now_ms, action, network, channel, count as i64],
        )?;
        Ok(())
    }

    /// True if `needle` appears anywhere in the search index. For tests of
    /// deletion.
    #[doc(hidden)]
    pub fn index_contains(&self, term: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH ?1",
            [format!("\"{}\"", term.replace('"', ""))],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }
}

fn stored(r: &Row<'_>) -> rusqlite::Result<Stored> {
    let kind: String = r.get(7)?;
    Ok(Stored {
        id: r.get(0)?,
        message: ChatMessage {
            network: r.get(1)?,
            channel: r.get(2)?,
            msgid: r.get(3)?,
            ts_ms: r.get(4)?,
            nick: r.get(5)?,
            account: r.get(6)?,
            kind: if kind == "action" { Kind::Action } else { Kind::Message },
            text: r.get(8)?,
        },
    })
}

/// Turn free text into quoted FTS5 terms, so user input is never parsed as
/// query syntax.
fn terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(12)
        .map(|t| format!("\"{t}\""))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, ts: i64, nick: &str, account: Option<&str>, text: &str) -> ChatMessage {
        ChatMessage {
            network: "net".into(),
            channel: "#rust".into(),
            msgid: id.into(),
            ts_ms: ts,
            nick: nick.into(),
            account: account.map(Into::into),
            kind: Kind::Message,
            text: text.into(),
        }
    }

    fn seeded() -> Store {
        let s = Store::open_in_memory().unwrap();
        for m in [
            msg("1", 1000, "alice", Some("alice"), "the borrow checker rejects two mutable borrows"),
            msg("2", 2000, "bob", None, "try splitting the struct so borrows don't overlap"),
            msg("3", 3000, "Alice", None, "impostor talking about lifetimes"),
            msg("4", 4000, "carol", Some("carol"), "tokio select needs cancel safety"),
        ] {
            assert!(s.insert(&m).unwrap());
        }
        s
    }

    #[test]
    fn insert_is_idempotent_per_msgid() {
        let s = seeded();
        assert!(!s.insert(&msg("1", 9, "x", None, "dup")).unwrap());
        assert_eq!(s.stats().unwrap()[0].messages, 4);
    }

    #[test]
    fn search_ranks_stems_and_scopes() {
        let s = seeded();
        let hits = s.search("net", Some("#rust"), "borrowing", 10).unwrap();
        assert_eq!(hits.len(), 2, "porter stemming should match borrow/borrows");
        assert!(s.search("net", Some("#other"), "borrow", 10).unwrap().is_empty());
        assert!(s.search("other", None, "borrow", 10).unwrap().is_empty());
        // All-words first, then any-word fallback.
        let hits = s.search("net", None, "tokio borrow", 10).unwrap();
        assert_eq!(hits.len(), 3);
        // Query syntax is inert.
        assert!(s.search("net", None, "\" OR NOT ( * : ^", 10).unwrap().is_empty());
        assert_eq!(s.search("net", None, "text:tokio AND", 10).unwrap().len(), 1);
    }

    #[test]
    fn forget_respects_identity_and_clears_the_index() {
        let s = seeded();
        // An unauthenticated "Alice" cannot delete the account holder's history.
        let nick = Identity::new("ALICE", None);
        assert_eq!(s.count_for("net", &nick).unwrap(), 1);
        assert_eq!(s.forget("net", &nick, 0).unwrap(), 1);
        assert!(!s.index_contains("impostor").unwrap());
        assert!(s.index_contains("checker").unwrap());

        let account = Identity::new("whatever", Some("Alice"));
        assert_eq!(s.forget("net", &account, 0).unwrap(), 1);
        assert!(!s.index_contains("checker").unwrap());
        assert!(s.search("net", None, "mutable", 10).unwrap().is_empty());
    }

    #[test]
    fn redaction_and_retention_delete() {
        let s = seeded();
        assert_eq!(s.delete_by_msgid("net", "2", 0).unwrap(), 1);
        assert_eq!(s.delete_by_msgid("net", "2", 0).unwrap(), 0);
        assert_eq!(s.purge_older_than("net", "#rust", 3500, 0).unwrap(), 2);
        let left = s.stats().unwrap();
        assert_eq!((left[0].messages, left[0].oldest_ms), (1, 4000));
        assert_eq!(s.purge_channel("net", "#rust", 0).unwrap(), 1);
        assert!(s.stats().unwrap().is_empty());
        assert!(!s.index_contains("tokio").unwrap());
    }

    #[test]
    fn opt_out_round_trip() {
        let s = seeded();
        let bob = Identity::new("bob", None);
        assert!(!s.is_opted_out("net", &bob).unwrap());
        s.set_opted_out("net", &bob, true, 1).unwrap();
        s.set_opted_out("net", &bob, true, 2).unwrap();
        assert!(s.is_opted_out("net", &bob).unwrap());
        assert!(!s.is_opted_out("net", &Identity::new("bob", Some("bob"))).unwrap());
        s.set_opted_out("net", &bob, false, 3).unwrap();
        assert!(!s.is_opted_out("net", &bob).unwrap());
    }

    #[test]
    fn informed_once_until_window_passes() {
        let s = seeded();
        assert!(s.mark_informed("net", "#rust", "n:dave", 100, 0).unwrap());
        assert!(!s.mark_informed("net", "#rust", "n:dave", 200, 0).unwrap());
        assert!(s.mark_informed("net", "#rust", "n:dave", 300, 150).unwrap());
    }

    #[test]
    fn context_and_export() {
        let s = seeded();
        let hit = &s.search("net", None, "splitting", 1).unwrap()[0];
        let ctx = s.context(hit.stored.id, 1, 1).unwrap();
        let ids: Vec<&str> = ctx.iter().map(|m| m.message.msgid.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3"]);

        let mut buf = Vec::new();
        assert_eq!(s.export(Some("net"), Some("#rust"), &mut buf).unwrap(), 4);
        let first: ChatMessage =
            serde_json::from_str(String::from_utf8(buf).unwrap().lines().next().unwrap()).unwrap();
        assert_eq!(first, msg("1", 1000, "alice", Some("alice"), "the borrow checker rejects two mutable borrows"));
    }
}

//! The Librarian: turns IRC traffic into stored, searchable history under the
//! community's consent rules, and answers members' requests.
//!
//! It is deliberately not an AI agent. Every answer it gives is a list of
//! original messages; nothing is generated and nothing leaves the machine.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use oc_irc::Message;
use oc_knowledge::{decide, ChannelPolicy, ChatMessage, Decision, Identity, Kind, Store};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

pub type Error = oc_knowledge::Error;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How often the channel as a whole is reminded that it is indexed.
const ANNOUNCE_EVERY_MS: i64 = 7 * DAY_MS;
const MAX_HITS: usize = 3;
const MAX_SNIPPET_CHARS: usize = 240;

pub struct Librarian {
    store: Store,
    network: String,
    policies: HashMap<String, ChannelPolicy>,
}

impl Librarian {
    /// `policies` maps channel names to what their operators have allowed.
    pub fn new(
        store: Store,
        network: impl Into<String>,
        policies: impl IntoIterator<Item = (String, ChannelPolicy)>,
    ) -> Self {
        Librarian {
            store,
            network: network.into(),
            policies: policies
                .into_iter()
                .map(|(name, p)| (name.to_ascii_lowercase(), p))
                .collect(),
        }
    }

    /// Channels the bot should be present in.
    pub fn channels(&self) -> impl Iterator<Item = &str> {
        self.policies.keys().map(String::as_str)
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Process one message from the server. `me` is the bot's current nick.
    /// Returns the messages to send in response.
    pub fn handle(&self, me: &str, msg: &Message, now_ms: i64) -> Result<Vec<Message>, Error> {
        match msg.command.as_str() {
            "PRIVMSG" => self.on_privmsg(me, msg, now_ms),
            "JOIN" => self.on_join(me, msg, now_ms),
            "REDACT" => {
                if let Some(msgid) = msg.param(1) {
                    self.store.delete_by_msgid(&self.network, msgid, now_ms)?;
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Enforce every channel's retention limit. Returns how many messages
    /// were deleted.
    pub fn apply_retention(&self, now_ms: i64) -> Result<usize, Error> {
        let mut total = 0;
        for (channel, policy) in &self.policies {
            if let Some(days) = policy.retention_days {
                let cutoff = now_ms - i64::from(days) * DAY_MS;
                total += self.store.purge_older_than(&self.network, channel, cutoff, now_ms)?;
            }
        }
        Ok(total)
    }

    fn on_privmsg(&self, me: &str, msg: &Message, now_ms: i64) -> Result<Vec<Message>, Error> {
        let (Some(nick), Some(target), Some(text)) = (msg.nick(), msg.param(0), msg.param(1))
        else {
            return Ok(Vec::new());
        };
        if nick.eq_ignore_ascii_case(me) {
            return Ok(Vec::new());
        }
        let from_bot = msg.tag("bot").is_some();
        let who = Identity::new(nick, msg.tag("account"));

        if !is_channel(target) {
            // A private message: act on it, never store it. Bots are ignored
            // so two bots cannot talk each other into a loop.
            if !target.eq_ignore_ascii_case(me) || from_bot || text.starts_with('\x01') {
                return Ok(Vec::new());
            }
            let lines = self.command(me, nick, &who, None, text, now_ms)?;
            return Ok(lines.iter().map(|l| Message::notice(nick, l)).collect());
        }

        let channel = target.to_ascii_lowercase();
        if let Some(request) = addressed_to(me, text) {
            if from_bot {
                return Ok(Vec::new());
            }
            let lines = self.command(me, nick, &who, Some(&channel), request, now_ms)?;
            return Ok(lines
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let line = if i == 0 { format!("{nick}: {l}") } else { format!("  {l}") };
                    Message::privmsg(&channel, &line)
                })
                .collect());
        }

        let (kind, body) = match text.strip_prefix("\x01ACTION ") {
            Some(action) => (Kind::Action, action.trim_end_matches('\x01')),
            None if text.starts_with('\x01') => return Ok(Vec::new()),
            None => (Kind::Message, text),
        };

        let opted_out = self.store.is_opted_out(&self.network, &who)?;
        match decide(self.policies.get(&channel), opted_out, from_bot, body) {
            Decision::Store => {
                let ts_ms = msg.tag("time").and_then(parse_time).unwrap_or(now_ms);
                let msgid = match msg.tag("msgid") {
                    Some(id) if !id.is_empty() => id.to_string(),
                    _ => local_msgid(&channel, ts_ms, nick, body),
                };
                self.store.insert(&ChatMessage {
                    network: self.network.clone(),
                    channel,
                    msgid,
                    ts_ms,
                    nick: nick.to_string(),
                    account: match &who {
                        Identity::Account(a) => Some(a.clone()),
                        Identity::Nick(_) => None,
                    },
                    kind,
                    text: body.to_string(),
                })?;
            }
            Decision::Skip(reason) => tracing::trace!(?reason, "not storing message"),
        }
        Ok(Vec::new())
    }

    fn on_join(&self, me: &str, msg: &Message, now_ms: i64) -> Result<Vec<Message>, Error> {
        let (Some(nick), Some(channel)) = (msg.nick(), msg.param(0)) else {
            return Ok(Vec::new());
        };
        let channel = channel.to_ascii_lowercase();
        let Some(policy) = self.policies.get(&channel).filter(|p| p.index) else {
            return Ok(Vec::new());
        };
        let notice = disclosure(me, policy);

        if nick.eq_ignore_ascii_case(me) {
            let due = self.store.mark_informed(
                &self.network,
                &channel,
                "*",
                now_ms,
                now_ms - ANNOUNCE_EVERY_MS,
            )?;
            return Ok(if due { vec![Message::notice(&channel, &notice)] } else { Vec::new() });
        }

        // Tell each newcomer once, privately, before they have said much.
        let who = Identity::new(nick, msg.tag("account"));
        let first_time =
            self.store.mark_informed(&self.network, &channel, &who.key(), now_ms, i64::MIN)?;
        Ok(if first_time {
            vec![Message::notice(nick, &format!("[{channel}] {notice}"))]
        } else {
            Vec::new()
        })
    }

    fn command(
        &self,
        me: &str,
        nick: &str,
        who: &Identity,
        channel: Option<&str>,
        request: &str,
        now_ms: i64,
    ) -> Result<Vec<String>, Error> {
        let request = request.trim();
        let (verb, rest) = request.split_once(char::is_whitespace).unwrap_or((request, ""));
        let rest = rest.trim();
        let caveat = if who.is_verified() {
            ""
        } else {
            " You are not logged in to an account, so this covers this nickname only while not logged in."
        };

        Ok(match (verb.to_ascii_lowercase().as_str(), rest.to_ascii_lowercase().as_str()) {
            ("search" | "find", _) => self.search(channel, rest)?,
            ("optout" | "opt-out", _) | ("opt", "out") => {
                self.store.set_opted_out(&self.network, who, true, now_ms)?;
                let n = self.store.forget(&self.network, who, now_ms)?;
                vec![format!(
                    "Done. I deleted {n} stored message(s) of yours and will not store new ones. \
                     Say \"optin\" to reverse this.{caveat}"
                )]
            }
            ("optin" | "opt-in", _) | ("opt", "in") => {
                self.store.set_opted_out(&self.network, who, false, now_ms)?;
                vec!["Done. Your messages in indexed channels will be stored from now on.".into()]
            }
            ("forget", _) => {
                let n = self.store.forget(&self.network, who, now_ms)?;
                vec![format!(
                    "Done. I deleted {n} stored message(s) of yours. New messages are still \
                     stored unless you say \"optout\".{caveat}"
                )]
            }
            ("privacy" | "status", _) => {
                let scope = match channel.map(|c| (c, self.policies.get(c).filter(|p| p.index))) {
                    Some((c, Some(p))) => {
                        format!("{c} is stored for keyword search{}. ", retention(p))
                    }
                    Some((c, None)) => format!("{c} is not stored. "),
                    None => String::new(),
                };
                let out = self.store.is_opted_out(&self.network, who)?;
                let held = self.store.count_for(&self.network, who)?;
                vec![format!(
                    "{scope}You are {}; I hold {held} message(s) of yours. Private messages are \
                     never stored and nothing is sent to an AI service.",
                    if out { "opted out" } else { "included" }
                )]
            }
            _ => vec![format!(
                "I'm {me}, this community's librarian bot. Commands: search <words>, privacy, \
                 optout, optin, forget. In a channel, address me as \"{me}: search …\". \
                 Start a message with [off] to keep it unrecorded, {nick}."
            )],
        })
    }

    fn search(&self, channel: Option<&str>, query: &str) -> Result<Vec<String>, Error> {
        // Answering by private message would show channel history to people
        // who may not be in the channel.
        let Some(channel) = channel else {
            return Ok(vec!["Please ask in the channel whose history you want to search.".into()]);
        };
        if self.policies.get(channel).is_none_or(|p| !p.index) {
            return Ok(vec![format!("{channel} is not stored, so there is nothing to search.")]);
        }
        if query.is_empty() {
            return Ok(vec!["What should I search for? Try: search <words>".into()]);
        }
        let hits = self.store.search(&self.network, Some(channel), query, MAX_HITS)?;
        if hits.is_empty() {
            return Ok(vec![format!("No stored messages in {channel} match \"{query}\".")]);
        }
        let mut lines = vec![format!("Best matches in {channel} for \"{query}\":")];
        for hit in &hits {
            let m = &hit.stored.message;
            let snippet: String = hit.snippet.chars().take(MAX_SNIPPET_CHARS).collect();
            lines.push(match m.kind {
                Kind::Message => format!("[{}] <{}> {}", format_time(m.ts_ms), m.nick, snippet),
                Kind::Action => format!("[{}] * {} {}", format_time(m.ts_ms), m.nick, snippet),
            });
        }
        Ok(lines)
    }
}

fn disclosure(me: &str, policy: &ChannelPolicy) -> String {
    format!(
        "I'm {me}, a bot. With the operators' permission, messages here are stored so members \
         can search past discussions{}. Nothing is sent to an AI service. Say \"{me}: optout\" \
         to exclude yourself, start a message with [off] to keep it unrecorded, or \
         \"{me}: help\" for more.",
        retention(policy)
    )
}

fn retention(policy: &ChannelPolicy) -> String {
    match policy.retention_days {
        Some(d) => format!(" and deleted after {d} days"),
        None => String::new(),
    }
}

fn is_channel(target: &str) -> bool {
    target.starts_with(['#', '&'])
}

/// If `text` is addressed to `me` ("me: …" or "me, …"), the rest of it.
fn addressed_to<'a>(me: &str, text: &'a str) -> Option<&'a str> {
    let head = text.get(..me.len())?;
    if !head.eq_ignore_ascii_case(me) {
        return None;
    }
    let rest = text[me.len()..].strip_prefix([':', ','])?;
    Some(rest.trim())
}

fn parse_time(s: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok()
}

/// "2026-12-01 14:03" in UTC.
pub fn format_time(ts_ms: i64) -> String {
    match OffsetDateTime::from_unix_timestamp(ts_ms.div_euclid(1000)) {
        Ok(t) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute()
        ),
        Err(_) => "unknown time".into(),
    }
}

/// An id for messages from servers that do not supply one.
fn local_msgid(channel: &str, ts_ms: i64, nick: &str, text: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (channel, nick, text).hash(&mut h);
    format!("local:{ts_ms}:{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "librarian";
    const NOW: i64 = 1_796_000_000_000;

    fn lib() -> Librarian {
        let on = ChannelPolicy { index: true, retention_days: Some(30), index_bots: false };
        let off = ChannelPolicy { index: false, retention_days: None, index_bots: false };
        Librarian::new(
            Store::open_in_memory().unwrap(),
            "testnet",
            [("#Rust".to_string(), on), ("#private".to_string(), off)],
        )
    }

    fn say(l: &Librarian, line: &str) -> Vec<String> {
        l.handle(ME, &Message::parse(line).unwrap(), NOW)
            .unwrap()
            .iter()
            .map(Message::to_line)
            .collect()
    }

    fn count(l: &Librarian) -> i64 {
        l.store().stats().unwrap().iter().map(|s| s.messages).sum()
    }

    #[test]
    fn stores_only_what_policy_allows() {
        let l = lib();
        say(&l, "@msgid=a;time=2026-12-01T14:03:00.000Z :alice!u@h PRIVMSG #rust :lifetimes are hard");
        say(&l, ":alice!u@h PRIVMSG #RUST :\x01ACTION ponders lifetimes\x01");
        assert_eq!(count(&l), 2);

        say(&l, ":alice!u@h PRIVMSG #private :not indexed");
        say(&l, ":alice!u@h PRIVMSG #unknown :not configured");
        say(&l, ":alice!u@h PRIVMSG #rust :[off] between us");
        say(&l, "@bot :otherbot!u@h PRIVMSG #rust :automated lifetimes digest");
        say(&l, ":alice!u@h PRIVMSG #rust :\x01VERSION\x01");
        say(&l, ":alice!u@h PRIVMSG librarian :a private message about lifetimes");
        say(&l, ":alice!u@h PRIVMSG #rust :librarian: search lifetimes");
        say(&l, ":alice!u@h NOTICE #rust :notices are not stored");
        say(&l, ":librarian!u@h PRIVMSG #rust :my own echo");
        assert_eq!(count(&l), 2);

        let stored = &l.store().search("testnet", None, "hard", 1).unwrap()[0].stored.message;
        assert_eq!(stored.msgid, "a");
        assert_eq!(format_time(stored.ts_ms), "2026-12-01 14:03");
    }

    #[test]
    fn search_answers_in_channel_with_sources() {
        let l = lib();
        say(&l, "@time=2026-12-01T14:03:00Z :alice!u@h PRIVMSG #rust :use Rc<RefCell<T>> for shared mutation");
        let out = say(&l, ":bob!u@h PRIVMSG #rust :Librarian, find refcell");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], "PRIVMSG #rust :bob: Best matches in #rust for \"refcell\":");
        assert_eq!(
            out[1],
            "PRIVMSG #rust :  [2026-12-01 14:03] <alice> use Rc<RefCell<T>> for shared mutation"
        );

        let none = say(&l, ":bob!u@h PRIVMSG #rust :librarian: search nothinglikethis");
        assert!(none[0].contains("No stored messages"));
        let off = say(&l, ":bob!u@h PRIVMSG #private :librarian: search refcell");
        assert!(off[0].contains("not stored"));
        // No channel history over private message.
        let pm = say(&l, ":mallory!u@h PRIVMSG librarian :search refcell");
        assert_eq!(
            pm,
            ["NOTICE mallory :Please ask in the channel whose history you want to search."]
        );
        // Bots get no answer.
        assert!(say(&l, "@bot :b!u@h PRIVMSG #rust :librarian: search refcell").is_empty());
        // A longer word starting with the nick is not an address.
        assert!(say(&l, ":bob!u@h PRIVMSG #rust :librarians: search refcell").is_empty());
    }

    #[test]
    fn opt_out_deletes_and_stops_storing() {
        let l = lib();
        say(&l, "@account=alice :alice!u@h PRIVMSG #rust :first");
        say(&l, ":bob!u@h PRIVMSG #rust :second");
        // Someone using alice's nick without her account cannot remove her history.
        let out = say(&l, ":alice!x@evil PRIVMSG librarian :optout");
        assert!(out[0].contains("deleted 0 stored message(s)"), "{out:?}");
        assert!(out[0].contains("not logged in"));
        assert_eq!(count(&l), 2);

        let out = say(&l, "@account=alice :alice!u@h PRIVMSG #rust :librarian: optout");
        assert!(out[0].starts_with("PRIVMSG #rust :alice: Done. I deleted 1 stored"), "{out:?}");
        say(&l, "@account=alice :alice!u@h PRIVMSG #rust :third");
        assert_eq!(count(&l), 1);

        let status = say(&l, "@account=alice :alice!u@h PRIVMSG #rust :librarian: privacy");
        assert!(status[0].contains("opted out; I hold 0"), "{status:?}");
        assert!(status[0].contains("deleted after 30 days"));

        say(&l, "@account=alice :alice!u@h PRIVMSG librarian :optin");
        say(&l, "@account=alice :alice!u@h PRIVMSG #rust :fourth");
        assert_eq!(count(&l), 2);

        let out = say(&l, ":bob!u@h PRIVMSG librarian :forget");
        assert!(out[0].contains("deleted 1 stored"));
        say(&l, ":bob!u@h PRIVMSG #rust :fifth");
        assert_eq!(count(&l), 2);
    }

    #[test]
    fn discloses_on_join_once() {
        let l = lib();
        let out = say(&l, ":librarian!u@h JOIN #Rust");
        assert_eq!(out.len(), 1);
        assert!(out[0].starts_with("NOTICE #rust :I'm librarian, a bot."), "{out:?}");
        assert!(say(&l, ":librarian!u@h JOIN #rust").is_empty(), "no repeat on reconnect");
        assert!(say(&l, ":librarian!u@h JOIN #private").is_empty());

        let out = say(&l, ":dave!u@h JOIN #rust");
        assert!(out[0].starts_with("NOTICE dave :[#rust] I'm librarian, a bot."), "{out:?}");
        assert!(say(&l, ":dave!u@h JOIN #rust").is_empty());
        assert!(say(&l, ":dave!u@h JOIN #private").is_empty());
    }

    #[test]
    fn redaction_and_retention() {
        let l = lib();
        say(&l, "@msgid=keep :a!u@h PRIVMSG #rust :fresh message");
        say(&l, "@msgid=gone :a!u@h PRIVMSG #rust :regretted message");
        say(&l, "@msgid=old;time=2026-01-01T00:00:00Z :a!u@h PRIVMSG #rust :ancient message");
        say(&l, ":a!u@h REDACT #rust gone :oops");
        assert_eq!(count(&l), 2);
        assert_eq!(l.apply_retention(NOW).unwrap(), 1);
        assert_eq!(count(&l), 1);
        assert!(!l.store().index_contains("ancient").unwrap());
    }
}

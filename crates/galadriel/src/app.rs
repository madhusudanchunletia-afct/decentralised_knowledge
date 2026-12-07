//! What Galadriel does in a chat space, independent of any chat platform.
//!
//! The platform adapter turns its events into [`Event`]s and implements
//! [`Chat`]; everything here is the same for Google Chat or anything else.

use std::collections::HashSet;

use crate::card::{Kind, Person};
use crate::draft;
use crate::store::{CardStore, Error as StoreError, Status, StoredCard};
use crate::transcript::{Msg, Transcript};

/// Something that happened in a space the app belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Added { space: String, space_name: String },
    Removed { space: String },
    /// Someone addressed the app. `text` excludes the mention itself.
    Mention { space: String, user: Person, text: String },
    /// Someone pressed a button on a card.
    Click { space: String, user: Person, function: String, card_id: i64 },
}

/// A message for the app to send.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outgoing {
    pub text: String,
    pub card: Option<CardView>,
    /// Messages with the same key are grouped into one thread.
    pub thread_key: Option<String>,
    /// If set, only this person sees the message.
    pub private_to: Option<String>,
}

/// A card as shown in the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    pub title: String,
    pub subtitle: String,
    pub paragraphs: Vec<String>,
    pub link: Option<String>,
    /// (label, function) pairs; each carries the card id back when pressed.
    pub buttons: Vec<(String, String)>,
    pub card_id: i64,
}

/// The chat platform, as far as Galadriel needs it.
pub trait Chat {
    /// Human-written messages in a space with a timestamp after `since`,
    /// oldest first.
    fn list_messages(&self, space: &str, since: &str) -> anyhow::Result<Vec<Msg>>;
    /// Send a message; returns the platform's name for it.
    fn post(&self, space: &str, out: &Outgoing) -> anyhow::Result<String>;
    /// Replace a message the app sent earlier.
    fn update(&self, message: &str, out: &Outgoing) -> anyhow::Result<()>;
}

/// The model that drafts cards. Returns its raw reply.
pub trait Drafter {
    fn draft(&self, t: &Transcript) -> anyhow::Result<String>;
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// The name people address the app by, used in its own messages.
    pub name: String,
    /// How far back each drafting pass reads, so an answer can be matched to
    /// a question asked days earlier.
    pub window_days: i64,
    /// Drafting waits until at least this many new messages have arrived.
    pub min_new_messages: usize,
    /// Most cards put in front of a space in one pass. The rest wait.
    pub max_cards_per_sync: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { name: "Galadriel".into(), window_days: 14, min_new_messages: 10, max_cards_per_sync: 5 }
    }
}

pub struct Galadriel<C: Chat, D: Drafter> {
    pub store: CardStore,
    pub chat: C,
    pub drafter: Option<D>,
    pub settings: Settings,
}

/// What one drafting pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub new_messages: usize,
    pub drafted: usize,
    pub posted: usize,
    pub skipped: Option<&'static str>,
}

impl<C: Chat, D: Drafter> Galadriel<C, D> {
    pub fn handle(&mut self, event: Event, now: &str) -> anyhow::Result<()> {
        match event {
            Event::Added { space, space_name } => {
                // Only what is said from now on is read, never the backlog
                // from before the space chose to add the app.
                self.store.activate(&space, &space_name, now)?;
                self.say(&space, &self.introduction())?;
            }
            Event::Removed { space } => {
                // Approved cards are kept; nothing else about the space is read again.
                self.store.deactivate(&space)?;
            }
            Event::Mention { space, user, text } => self.on_mention(&space, &user, &text, now)?,
            Event::Click { space, user, function, card_id } => {
                let approve = match function.as_str() {
                    "approve" => true,
                    "reject" => false,
                    _ => return Ok(()),
                };
                self.decide(&space, &user, card_id, approve)?;
            }
        }
        Ok(())
    }

    /// Read what is new in a space, draft cards from it and post them for
    /// approval. `force` drafts even when little has been said.
    pub fn sync(&mut self, space: &str, now: &str, force: bool) -> anyhow::Result<SyncReport> {
        let mut report = SyncReport::default();
        if !self.store.is_active(space)? {
            report.skipped = Some("the app is not in this space");
            return Ok(report);
        }
        let cursor = self.store.cursor(space)?.unwrap_or_else(|| now.to_string());
        // Read back far enough to pair an answer with an earlier question,
        // but never further than the moment the app was added.
        let window_start = days_before(now, self.settings.window_days);
        let since = match self.store.added_at(space)? {
            Some(added) if added > window_start => added,
            _ => window_start,
        };

        let opted_out = self.store.opted_out(space)?;
        let messages: Vec<Msg> = self
            .chat
            .list_messages(space, &since)?
            .into_iter()
            .filter(|m| !opted_out.contains(m.author_id.as_deref().unwrap_or(&m.author)))
            .collect();
        let new_ids: HashSet<String> =
            messages.iter().filter(|m| m.ts > cursor).map(|m| m.id.clone()).collect();
        report.new_messages = new_ids.len();

        if new_ids.len() >= self.settings.min_new_messages || (force && !new_ids.is_empty()) {
            let Some(drafter) = &self.drafter else {
                report.skipped = Some("no drafting model is configured");
                self.post_backlog(space, &mut report)?;
                return Ok(report);
            };
            let transcript =
                Transcript { source: "chat".into(), space: space.to_string(), messages };
            let reply = drafter.draft(&transcript)?;
            let drafted = draft::ground(draft::parse(&reply)?, &transcript);

            for card in &drafted.cards {
                // Only cards that rest on something new. The rest were
                // considered in an earlier pass.
                if !card.sources.iter().any(|s| new_ids.contains(s)) {
                    continue;
                }
                // A draft on the same messages is already waiting for approval.
                if self.store.overlapping(space, &card.sources, &[Status::Draft])?.is_some() {
                    continue;
                }
                // Shares sources with an approved card: this is its update.
                let replaces = self.store.overlapping(space, &card.sources, &[Status::Approved])?;
                self.store.add(space, card, replaces)?;
                report.drafted += 1;
            }
            for gap in &drafted.gaps {
                if gap.sources.iter().any(|s| new_ids.contains(s)) {
                    self.store.add_gap(space, gap)?;
                }
            }
            if let Some(latest) = transcript.messages.iter().map(|m| m.ts.as_str()).max() {
                if latest > cursor.as_str() {
                    self.store.set_cursor(space, latest)?;
                }
            }
        } else {
            report.skipped = Some("not enough new messages yet");
        }

        self.post_backlog(space, &mut report)?;
        Ok(report)
    }

    fn post_backlog(&mut self, space: &str, report: &mut SyncReport) -> anyhow::Result<()> {
        let ids = self.store.unposted(space)?;
        for id in ids.into_iter().take(self.settings.max_cards_per_sync) {
            let stored = self.store.get(id)?;
            let name = self.chat.post(space, &self.render(&stored))?;
            self.store.set_posted(id, &name)?;
            report.posted += 1;
        }
        Ok(())
    }

    fn on_mention(&mut self, space: &str, user: &Person, text: &str, now: &str) -> anyhow::Result<()> {
        let text = text.trim();
        let (verb, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        match verb.to_lowercase().as_str() {
            "" | "help" => self.say(space, &self.help())?,
            "optout" | "opt-out" => {
                self.store.set_opted_out(space, &user.id, true)?;
                let rejected = self.store.reject_drafts_quoting(space, &user.id)?;
                for id in &rejected {
                    self.refresh(*id)?;
                }
                self.whisper(space, user, &format!(
                    "Done. I will not read your messages in this space from now on, and I have \
                     discarded {} draft card(s) that quoted you. Cards you already approved stay. \
                     Say \"optin\" to reverse this.",
                    rejected.len()
                ))?;
            }
            "optin" | "opt-in" => {
                self.store.set_opted_out(space, &user.id, false)?;
                self.whisper(space, user, "Done. Your messages in this space are included again.")?;
            }
            "draft" | "sync" => {
                let r = self.sync(space, now, true)?;
                let note = match (r.posted, r.skipped) {
                    (0, Some(why)) => format!("Nothing to draft: {why}."),
                    (0, None) => "I read the new messages and found nothing worth a card.".into(),
                    (n, _) => format!("Posted {n} draft card(s) for approval."),
                };
                self.say(space, &note)?;
            }
            "gaps" => {
                let gaps = self.store.gaps(space)?;
                let body = if gaps.is_empty() {
                    "No unanswered questions on record.".to_string()
                } else {
                    let list: Vec<String> = gaps.iter().map(|g| format!("• {g}")).collect();
                    format!("Questions asked here that nobody answered:\n{}", list.join("\n"))
                };
                self.say(space, &body)?;
            }
            "edit" => self.on_edit(space, user, rest)?,
            _ => self.answer(space, text)?,
        }
        Ok(())
    }

    /// "edit 12: new answer"
    fn on_edit(&mut self, space: &str, user: &Person, rest: &str) -> anyhow::Result<()> {
        let parsed = rest.split_once(':').and_then(|(id, answer)| {
            let id = id.trim().trim_start_matches('#').parse::<i64>().ok()?;
            let answer = answer.trim();
            (!answer.is_empty()).then_some((id, answer))
        });
        let Some((id, answer)) = parsed else {
            return self.whisper(space, user, "To change a draft card, say: edit <card number>: <new answer>");
        };
        if !self.card_in_space(id, space)? {
            return self.whisper(space, user, &format!("There is no card {id} in this space."));
        }
        match self.store.edit(id, &user.id, answer) {
            Ok(_) => self.refresh(id),
            Err(e @ (StoreError::NotQuoted(_) | StoreError::Closed(..) | StoreError::NoSuchCard(_))) => {
                self.whisper(space, user, &sentence(&e.to_string()))
            }
            Err(e) => Err(e.into()),
        }
    }

    fn decide(&mut self, space: &str, user: &Person, id: i64, approve: bool) -> anyhow::Result<()> {
        // A click can only act on a card of the space it came from.
        if !self.card_in_space(id, space)? {
            return Ok(());
        }
        match self.store.decide(id, &user.id, approve) {
            Ok(Status::Approved) => {
                self.refresh(id)?;
                // The card it replaced is no longer current; show that too.
                if let Some(old) = self.store.get(id)?.replaces {
                    self.refresh(old)?;
                }
                Ok(())
            }
            Ok(_) => self.refresh(id),
            Err(e @ (StoreError::NotQuoted(_) | StoreError::Closed(..))) => {
                self.whisper(space, user, &sentence(&e.to_string()))
            }
            Err(e) => Err(e.into()),
        }
    }

    fn answer(&self, space: &str, question: &str) -> anyhow::Result<()> {
        let hits = self.store.search(space, question, 3)?;
        if hits.is_empty() {
            return self.say(
                space,
                "I have no approved card on that yet. If someone here answers, I can draft one.",
            );
        }
        let mut lines = Vec::new();
        for h in &hits {
            let link = h.card.url.as_deref().map(|u| format!(" {u}")).unwrap_or_default();
            lines.push(format!(
                "*{}*\n{}{}\n_Card {} · as of {}_",
                h.card.question,
                h.card.answer,
                link,
                h.id,
                date(&h.card.as_of)
            ));
        }
        self.say(space, &lines.join("\n\n"))
    }

    fn card_in_space(&self, id: i64, space: &str) -> anyhow::Result<bool> {
        match self.store.get(id) {
            Ok(c) => Ok(c.space == space),
            Err(StoreError::NoSuchCard(_)) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Redraw a posted card after its state changed.
    fn refresh(&self, id: i64) -> anyhow::Result<()> {
        let stored = self.store.get(id)?;
        if let Some(message) = &stored.posted_as {
            self.chat.update(message, &self.render(&stored))?;
        }
        Ok(())
    }

    fn render(&self, c: &StoredCard) -> Outgoing {
        let kind = match c.card.kind {
            Kind::Answer => "answer",
            Kind::File => "file",
        };
        let names: Vec<&str> = c.card.people.iter().map(|p| p.name.as_str()).collect();
        let from = format!("From messages by {} · as of {}", names.join(", "), date(&c.card.as_of));
        let (subtitle, text, buttons) = match c.status {
            Status::Draft => {
                let waiting: Vec<String> = c.waiting_on.iter().map(|p| mention(&p.id)).collect();
                (
                    format!("Draft {kind} card {}", c.id),
                    format!("Waiting on {}. Kept only if everyone quoted approves.", waiting.join(" ")),
                    vec![("Approve".to_string(), "approve".to_string()), ("Reject".to_string(), "reject".to_string())],
                )
            }
            Status::Approved => (format!("Approved {kind} card {}", c.id), String::new(), vec![]),
            Status::Replaced => (format!("Replaced {kind} card {}", c.id), String::new(), vec![]),
            Status::Rejected => {
                return Outgoing {
                    text: format!("Card {} was rejected and its text discarded.", c.id),
                    card: None,
                    thread_key: Some(thread_key(&c.card.as_of)),
                    private_to: None,
                };
            }
        };
        let mut paragraphs = vec![c.card.answer.clone(), from];
        if let (Status::Draft, Some(old)) = (c.status, c.replaces) {
            paragraphs.push(format!("If approved, this replaces card {old}."));
        }
        Outgoing {
            text,
            card: Some(CardView {
                title: c.card.question.clone(),
                subtitle,
                paragraphs,
                link: c.card.url.clone(),
                buttons,
                card_id: c.id,
            }),
            thread_key: Some(thread_key(&c.card.as_of)),
            private_to: None,
        }
    }

    fn introduction(&self) -> String {
        let n = &self.settings.name;
        format!(
            "Hello, I'm {n}. Someone added me to this space, so here is what I do.\n\
             • I read the messages posted here from now on and draft short knowledge cards: \
             answers to questions that keep coming up, and where files live.\n\
             • A card is kept only if everyone quoted in it approves. Rejected cards are discarded.\n\
             • I keep cards, not your messages.\n\
             • Mention me with a question to search approved cards.\n\
             • \"@{n} optout\" stops me reading your messages. \"@{n} help\" lists everything.\n\
             Remove me from the space at any time to stop all of this."
        )
    }

    fn help(&self) -> String {
        let n = &self.settings.name;
        format!(
            "Mention me with:\n\
             • a question, to search approved cards\n\
             • draft, to draft cards from recent messages now\n\
             • edit <card number>: <new answer>, to reword a draft that quotes you\n\
             • gaps, to list questions nobody answered\n\
             • optout or optin, to exclude or include your own messages\n\
             Example: @{n} where is the latest tracker?"
        )
    }

    fn say(&self, space: &str, text: &str) -> anyhow::Result<()> {
        self.chat.post(space, &Outgoing { text: text.to_string(), ..Outgoing::default() })?;
        Ok(())
    }

    fn whisper(&self, space: &str, to: &Person, text: &str) -> anyhow::Result<()> {
        self.chat.post(
            space,
            &Outgoing { text: text.to_string(), private_to: Some(to.id.clone()), ..Outgoing::default() },
        )?;
        Ok(())
    }
}

/// How a person is addressed so the platform notifies them.
fn mention(person_id: &str) -> String {
    format!("<{person_id}>")
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), c.as_str()),
        None => String::new(),
    }
}

fn date(ts: &str) -> &str {
    ts.get(..10).unwrap_or(ts)
}

/// Draft cards from the same day share a thread, to keep the space tidy.
fn thread_key(as_of: &str) -> String {
    format!("galadriel-{}", date(as_of))
}

/// The timestamp `days` before `now`, in the same fixed format.
pub fn days_before(now: &str, days: i64) -> String {
    use time::format_description::well_known::Rfc3339;
    match time::OffsetDateTime::parse(now, &Rfc3339) {
        Ok(t) => format_ts(t - time::Duration::days(days)),
        Err(_) => now.to_string(),
    }
}

/// Timestamps are kept as UTC with millisecond precision, so they sort
/// correctly as text.
pub fn format_ts(t: time::OffsetDateTime) -> String {
    let t = t.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

/// Normalise any RFC 3339 timestamp to the fixed format above.
pub fn normalise_ts(ts: &str) -> Option<String> {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::parse(ts, &Rfc3339).ok().map(format_ts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeChat {
        messages: RefCell<Vec<Msg>>,
        posted: RefCell<Vec<(String, Outgoing)>>,
        updated: RefCell<Vec<(String, Outgoing)>>,
    }

    impl Chat for &FakeChat {
        fn list_messages(&self, _space: &str, since: &str) -> anyhow::Result<Vec<Msg>> {
            Ok(self.messages.borrow().iter().filter(|m| m.ts.as_str() > since).cloned().collect())
        }
        fn post(&self, space: &str, out: &Outgoing) -> anyhow::Result<String> {
            let mut posted = self.posted.borrow_mut();
            posted.push((space.to_string(), out.clone()));
            Ok(format!("{space}/messages/{}", posted.len()))
        }
        fn update(&self, message: &str, out: &Outgoing) -> anyhow::Result<()> {
            self.updated.borrow_mut().push((message.to_string(), out.clone()));
            Ok(())
        }
    }

    /// Replies with whatever the test queued, and records what it was shown.
    #[derive(Default)]
    struct FakeDrafter {
        replies: RefCell<Vec<String>>,
        seen: RefCell<Vec<Vec<String>>>,
    }

    impl Drafter for &FakeDrafter {
        fn draft(&self, t: &Transcript) -> anyhow::Result<String> {
            self.seen.borrow_mut().push(t.messages.iter().map(|m| m.id.clone()).collect());
            Ok(self.replies.borrow_mut().remove(0))
        }
    }

    const SPACE: &str = "spaces/census";
    const T0: &str = "2026-03-01T09:00:00.000Z";

    fn person(n: &str) -> Person {
        Person { id: format!("users/{}", n.to_lowercase()), name: n.to_string() }
    }

    fn msg(id: &str, day: u8, author: &str, text: &str) -> Msg {
        Msg {
            id: id.into(),
            ts: format!("2026-03-{day:02}T10:00:00.000Z"),
            author: author.into(),
            author_id: Some(format!("users/{}", author.to_lowercase())),
            thread: None,
            text: text.into(),
            links: vec![],
        }
    }

    fn app<'a>(chat: &'a FakeChat, drafter: &'a FakeDrafter) -> Galadriel<&'a FakeChat, &'a FakeDrafter> {
        let settings = Settings { min_new_messages: 2, max_cards_per_sync: 1, ..Settings::default() };
        let mut g = Galadriel {
            store: CardStore::open_in_memory().unwrap(),
            chat,
            drafter: Some(drafter),
            settings,
        };
        g.handle(Event::Added { space: SPACE.into(), space_name: "Census".into() }, T0).unwrap();
        g
    }

    fn reply(cards: &[(&str, &str, &[&str])]) -> String {
        let cards: Vec<_> = cards
            .iter()
            .map(|(q, a, s)| serde_json::json!({"kind": "answer", "question": q, "answer": a, "sources": s}))
            .collect();
        serde_json::json!({ "cards": cards, "gaps": [{"question": "Who books the van?", "sources": ["m2"]}] })
            .to_string()
    }

    #[test]
    fn introduces_itself_and_ignores_the_backlog() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        chat.messages.borrow_mut().push(msg("old", 1, "Asha", "said before the app was added"));
        chat.messages.borrow_mut()[0].ts = "2026-02-27T10:00:00.000Z".into();
        let mut g = app(&chat, &drafter);
        assert!(chat.posted.borrow()[0].1.text.starts_with("Hello, I'm Galadriel."));

        let r = g.sync(SPACE, "2026-03-02T09:00:00.000Z", true).unwrap();
        assert_eq!(r.new_messages, 0, "messages from before it was added are not new");
        assert!(drafter.seen.borrow().is_empty());

        // Nor are they shown to the model as context once drafting starts.
        chat.messages.borrow_mut().extend([msg("m1", 2, "Asha", "a"), msg("m2", 2, "Ben", "b")]);
        drafter.replies.borrow_mut().push(reply(&[]));
        g.sync(SPACE, "2026-03-03T09:00:00.000Z", false).unwrap();
        assert_eq!(drafter.seen.borrow()[0], ["m1", "m2"]);
    }

    #[test]
    fn drafts_posts_and_approves() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        let mut g = app(&chat, &drafter);
        chat.messages.borrow_mut().extend([
            msg("m1", 2, "Asha", "when is the deadline?"),
            msg("m2", 2, "Ben", "21 March"),
            msg("m3", 3, "Chidi", "fuel form is tab 2"),
        ]);
        drafter.replies.borrow_mut().push(reply(&[
            ("When is the deadline?", "21 March.", &["m1", "m2"]),
            ("Where is the fuel form?", "Tab 2.", &["m3"]),
        ]));

        let r = g.sync(SPACE, "2026-03-04T09:00:00.000Z", false).unwrap();
        assert_eq!((r.new_messages, r.drafted, r.posted), (3, 2, 1), "one card at a time");
        let (_, first) = chat.posted.borrow()[1].clone();
        let view = first.card.unwrap();
        assert_eq!(view.title, "When is the deadline?");
        assert_eq!(view.buttons.len(), 2);
        assert!(first.text.contains("<users/asha>") && first.text.contains("<users/ben>"));
        assert_eq!(g.store.gaps(SPACE).unwrap(), ["Who books the van?"]);

        // Someone not quoted cannot decide, and is told privately.
        let click = |who: &str, f: &str| Event::Click {
            space: SPACE.into(),
            user: person(who),
            function: f.into(),
            card_id: view.card_id,
        };
        g.handle(click("Mallory", "approve"), T0).unwrap();
        let (_, told) = chat.posted.borrow().last().unwrap().clone();
        assert_eq!(told.private_to.as_deref(), Some("users/mallory"));
        assert_eq!(g.store.status(view.card_id).unwrap(), Status::Draft);

        g.handle(click("Asha", "approve"), T0).unwrap();
        let (_, after_one) = chat.updated.borrow().last().unwrap().clone();
        assert!(after_one.text.contains("<users/ben>") && !after_one.text.contains("<users/asha>"));
        g.handle(click("Ben", "approve"), T0).unwrap();
        let (name, done) = chat.updated.borrow().last().unwrap().clone();
        assert_eq!(name, format!("{SPACE}/messages/2"));
        let done = done.card.unwrap();
        assert!(done.subtitle.starts_with("Approved") && done.buttons.is_empty());

        // A click from another space cannot touch this card.
        g.handle(
            Event::Click { space: "spaces/other".into(), user: person("Chidi"), function: "reject".into(), card_id: 2 },
            T0,
        )
        .unwrap();
        assert_eq!(g.store.status(2).unwrap(), Status::Draft);

        // The next pass posts the card that was held back, without redrafting.
        let r = g.sync(SPACE, "2026-03-04T10:00:00.000Z", false).unwrap();
        assert_eq!((r.new_messages, r.drafted, r.posted), (0, 0, 1));
        assert_eq!(drafter.seen.borrow().len(), 1);
    }

    #[test]
    fn answers_only_from_approved_cards() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        let mut g = app(&chat, &drafter);
        chat.messages.borrow_mut().extend([msg("m1", 2, "Asha", "deadline?"), msg("m2", 2, "Ben", "21 March")]);
        drafter.replies.borrow_mut().push(reply(&[("When is the deadline?", "21 March.", &["m2"])]));
        g.sync(SPACE, "2026-03-04T09:00:00.000Z", false).unwrap();

        let ask = Event::Mention { space: SPACE.into(), user: person("Dee"), text: "when is the deadline".into() };
        g.handle(ask.clone(), T0).unwrap();
        assert!(chat.posted.borrow().last().unwrap().1.text.starts_with("I have no approved card"));

        g.handle(Event::Click { space: SPACE.into(), user: person("Ben"), function: "approve".into(), card_id: 1 }, T0)
            .unwrap();
        g.handle(ask, T0).unwrap();
        let text = chat.posted.borrow().last().unwrap().1.text.clone();
        assert!(text.contains("21 March.") && text.contains("Card 1 · as of 2026-03-02"), "{text}");
    }

    #[test]
    fn a_correction_becomes_a_replacement() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        let mut g = app(&chat, &drafter);
        chat.messages.borrow_mut().extend([msg("m1", 2, "Asha", "deadline?"), msg("m2", 2, "Ben", "14 March")]);
        drafter.replies.borrow_mut().push(reply(&[("When is the deadline?", "14 March.", &["m1", "m2"])]));
        g.sync(SPACE, "2026-03-03T09:00:00.000Z", false).unwrap();
        for who in ["Asha", "Ben"] {
            g.handle(Event::Click { space: SPACE.into(), user: person(who), function: "approve".into(), card_id: 1 }, T0)
                .unwrap();
        }

        chat.messages.borrow_mut().extend([msg("m3", 5, "Ben", "correction, 21 March"), msg("m4", 5, "Asha", "ok")]);
        drafter.replies.borrow_mut().push(reply(&[("When is the deadline?", "21 March.", &["m1", "m3"])]));
        let r = g.sync(SPACE, "2026-03-06T09:00:00.000Z", false).unwrap();
        assert_eq!(r.drafted, 1);
        assert_eq!(drafter.seen.borrow()[1], ["m1", "m2", "m3", "m4"], "earlier context is shown again");
        let new = g.store.get(2).unwrap();
        assert_eq!(new.replaces, Some(1));
        assert_eq!(g.store.search(SPACE, "deadline", 3).unwrap()[0].card.answer, "14 March.");

        for who in ["Asha", "Ben"] {
            g.handle(Event::Click { space: SPACE.into(), user: person(who), function: "approve".into(), card_id: 2 }, T0)
                .unwrap();
        }
        let hits = g.store.search(SPACE, "deadline", 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].card.answer, "21 March.");
        assert_eq!(g.store.status(1).unwrap(), Status::Replaced);
    }

    #[test]
    fn opt_out_hides_messages_and_discards_drafts() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        let mut g = app(&chat, &drafter);
        chat.messages.borrow_mut().extend([msg("m1", 2, "Asha", "deadline?"), msg("m2", 2, "Ben", "21 March")]);
        drafter.replies.borrow_mut().push(reply(&[("When is the deadline?", "21 March.", &["m1", "m2"])]));
        g.sync(SPACE, "2026-03-03T09:00:00.000Z", false).unwrap();

        g.handle(Event::Mention { space: SPACE.into(), user: person("Ben"), text: "optout".into() }, T0).unwrap();
        assert_eq!(g.store.status(1).unwrap(), Status::Rejected);
        let (_, shown) = chat.updated.borrow().last().unwrap().clone();
        assert!(shown.card.is_none() && shown.text.contains("discarded"));

        chat.messages.borrow_mut().extend([msg("m3", 4, "Ben", "secret"), msg("m4", 4, "Asha", "a"), msg("m5", 4, "Asha", "b")]);
        drafter.replies.borrow_mut().push(reply(&[]));
        g.sync(SPACE, "2026-03-05T09:00:00.000Z", false).unwrap();
        let seen = drafter.seen.borrow()[1].clone();
        assert!(!seen.contains(&"m2".to_string()) && !seen.contains(&"m3".to_string()), "{seen:?}");
    }

    #[test]
    fn removal_stops_reading_and_edits_reset_approval() {
        let (chat, drafter) = (FakeChat::default(), FakeDrafter::default());
        let mut g = app(&chat, &drafter);
        chat.messages.borrow_mut().extend([msg("m1", 2, "Asha", "deadline?"), msg("m2", 2, "Ben", "21 March")]);
        drafter.replies.borrow_mut().push(reply(&[("When is the deadline?", "21 March.", &["m1", "m2"])]));
        g.sync(SPACE, "2026-03-03T09:00:00.000Z", false).unwrap();

        g.handle(Event::Click { space: SPACE.into(), user: person("Asha"), function: "approve".into(), card_id: 1 }, T0)
            .unwrap();
        g.handle(Event::Mention { space: SPACE.into(), user: person("Ben"), text: "edit 1: 21 March, 5pm".into() }, T0)
            .unwrap();
        let c = g.store.get(1).unwrap();
        assert_eq!(c.card.answer, "21 March, 5pm");
        assert_eq!(c.waiting_on, [person("Asha")]);

        g.handle(Event::Removed { space: SPACE.into() }, T0).unwrap();
        let r = g.sync(SPACE, "2026-03-09T09:00:00.000Z", true).unwrap();
        assert_eq!(r.skipped, Some("the app is not in this space"));
        assert_eq!(drafter.seen.borrow().len(), 1);
    }

    #[test]
    fn timestamps_normalise_and_sort() {
        assert_eq!(normalise_ts("2026-03-02T10:00:00Z").unwrap(), "2026-03-02T10:00:00.000Z");
        assert_eq!(normalise_ts("2026-03-02T12:00:00.123456+02:00").unwrap(), "2026-03-02T10:00:00.123Z");
        assert!(normalise_ts("2026-03-02T10:00:00.5Z").unwrap() > normalise_ts("2026-03-02T10:00:00Z").unwrap());
        assert_eq!(days_before("2026-03-02T10:00:00.000Z", 14), "2026-02-16T10:00:00.000Z");
    }
}

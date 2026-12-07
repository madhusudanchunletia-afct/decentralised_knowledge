//! Turning a transcript into draft cards: the prompt given to the model, and
//! the checks applied to whatever comes back.

use crate::card::{Card, Draft, Dropped, Gap, Kind, Person, Proposal};
use crate::transcript::Transcript;

pub const SYSTEM: &str = "\
You turn a group chat into a small set of knowledge cards for the people in \
that chat. The cards will be shown to the people quoted, who approve or \
reject them, so every card must be something the chat itself establishes.

Write two kinds of card:
- \"answer\": a question that is likely to be asked again, with the answer \
the chat settled on.
- \"file\": where a file or document lives. Set \"url\" to its link, copied \
exactly from the chat.

Rules:
1. Use only what the chat says. Never add outside knowledge or guesses.
2. When something is corrected or replaced later in the chat, the card states \
only the latest version. For a file, use the newest link.
3. When the same question is asked more than once, write one card.
4. Ignore jokes, sarcasm, small talk and anything said in passing that was \
not meant as information.
5. If people disagreed and did not settle it, do not write a card for it.
6. Each card cites in \"sources\" the ids of the messages that establish it, \
including the correction when there was one. Cite only ids that appear in the \
chat.
7. Keep the answer short and complete enough to read without the chat.
8. Do not name people in a card unless who does something is the answer.

Also list \"gaps\": real questions someone asked that nobody answered. Cite \
the message that asked.

Reply with JSON only, in this shape:
{\"cards\": [{\"kind\": \"answer\", \"question\": \"...\", \"answer\": \"...\", \
\"url\": null, \"sources\": [\"m001\"]}], \
\"gaps\": [{\"question\": \"...\", \"sources\": [\"m002\"]}]}";

/// The user turn: the chat, one message per line.
pub fn user_prompt(t: &Transcript) -> String {
    format!(
        "Group chat: {}\nEach line is: [message id] date time author (thread): text {{file: title <link>}}\n\n{}",
        t.space,
        t.render()
    )
}

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("the model's reply contains no JSON object")]
    NoJson,
    #[error("the model's reply is not the expected JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Read a model reply, tolerating code fences and text around the JSON.
pub fn parse(reply: &str) -> Result<Proposal, ParseError> {
    let start = reply.find('{').ok_or(ParseError::NoJson)?;
    let end = reply.rfind('}').ok_or(ParseError::NoJson)?;
    if end < start {
        return Err(ParseError::NoJson);
    }
    Ok(serde_json::from_str(&reply[start..=end])?)
}

/// Check every proposed card against the transcript and keep only those
/// whose provenance holds. Who to ask for approval and the card's date are
/// derived here from the cited messages, never taken from the model.
pub fn ground(proposal: Proposal, t: &Transcript) -> Draft {
    let by_id = t.by_id();
    let mut draft = Draft::default();

    for p in proposal.cards {
        let drop = |reason: String| Dropped { question: p.question.clone(), reason };

        if p.question.trim().is_empty() || p.answer.trim().is_empty() {
            draft.dropped.push(drop("empty question or answer".into()));
            continue;
        }
        let mut sources: Vec<String> = Vec::new();
        for s in &p.sources {
            if !sources.contains(s) {
                sources.push(s.clone());
            }
        }
        if sources.is_empty() {
            draft.dropped.push(drop("cites no messages".into()));
            continue;
        }
        if let Some(missing) = sources.iter().find(|s| !by_id.contains_key(s.as_str())) {
            draft.dropped.push(drop(format!("cites a message that does not exist: {missing}")));
            continue;
        }
        let cited: Vec<_> = sources.iter().map(|s| by_id[s.as_str()]).collect();

        let url = p.url.clone().filter(|u| !u.trim().is_empty());
        match (&p.kind, &url) {
            (Kind::File, None) => {
                draft.dropped.push(drop("file card without a link".into()));
                continue;
            }
            (_, Some(u)) => {
                // A link must have been shared in one of the cited messages.
                let shared = cited.iter().any(|m| m.links.iter().any(|l| &l.url == u));
                if !shared {
                    draft.dropped.push(drop(format!("link not found in the cited messages: {u}")));
                    continue;
                }
            }
            _ => {}
        }

        let mut people: Vec<Person> = Vec::new();
        for m in &cited {
            let id = m.author_id.clone().unwrap_or_else(|| m.author.clone());
            if !people.iter().any(|p| p.id == id) {
                people.push(Person { id, name: m.author.clone() });
            }
        }
        let as_of = cited.iter().map(|m| m.ts.as_str()).max().unwrap_or("").to_string();

        draft.cards.push(Card {
            kind: p.kind,
            question: p.question.trim().to_string(),
            answer: p.answer.trim().to_string(),
            url,
            sources,
            people,
            as_of,
        });
    }

    for g in proposal.gaps {
        let sources: Vec<String> =
            g.sources.into_iter().filter(|s| by_id.contains_key(s.as_str())).collect();
        if !g.question.trim().is_empty() && !sources.is_empty() {
            draft.gaps.push(Gap { question: g.question.trim().to_string(), sources });
        }
    }
    draft
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Proposed;
    use crate::transcript::{Link, Msg};

    fn chat() -> Transcript {
        let msg = |id: &str, ts: &str, author: &str, text: &str, url: Option<&str>| Msg {
            id: id.into(),
            ts: ts.into(),
            author: author.into(),
            author_id: None,
            thread: None,
            text: text.into(),
            links: url
                .map(|u| vec![Link { url: u.into(), title: "Tracker.xlsx".into() }])
                .unwrap_or_default(),
        };
        Transcript {
            source: "test".into(),
            space: "Ops".into(),
            messages: vec![
                msg("m1", "2026-03-02T09:00:00Z", "Asha", "deadline is the 14th", None),
                msg("m2", "2026-03-03T10:00:00Z", "Ben", "correction: 21st", None),
                msg("m3", "2026-03-04T11:00:00Z", "Asha", "tracker", Some("https://files.example/v2")),
            ],
        }
    }

    fn card(kind: Kind, url: Option<&str>, sources: &[&str]) -> Proposed {
        Proposed {
            kind,
            question: "q".into(),
            answer: "a".into(),
            url: url.map(Into::into),
            sources: sources.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn parse_tolerates_fences_and_chatter() {
        let p = parse("Here you go:\n```json\n{\"cards\": [], \"gaps\": []}\n```\n").unwrap();
        assert_eq!(p, Proposal::default());
        assert!(matches!(parse("no json here"), Err(ParseError::NoJson)));
        assert!(matches!(parse("{\"cards\": 3}"), Err(ParseError::Json(_))));
    }

    #[test]
    fn grounding_derives_people_and_date_from_sources() {
        let p = Proposal {
            cards: vec![card(Kind::Answer, None, &["m1", "m2", "m1"])],
            gaps: vec![],
        };
        let d = ground(p, &chat());
        assert_eq!(d.cards.len(), 1);
        assert_eq!(d.cards[0].sources, ["m1", "m2"]);
        let names: Vec<&str> = d.cards[0].people.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Asha", "Ben"]);
        assert_eq!(d.cards[0].as_of, "2026-03-03T10:00:00Z");
    }

    #[test]
    fn grounding_drops_what_it_cannot_verify() {
        let p = Proposal {
            cards: vec![
                card(Kind::Answer, None, &[]),
                card(Kind::Answer, None, &["m9"]),
                card(Kind::File, None, &["m3"]),
                card(Kind::File, Some("https://files.example/invented"), &["m3"]),
                card(Kind::File, Some("https://files.example/v2"), &["m1"]),
                card(Kind::File, Some("https://files.example/v2"), &["m3"]),
            ],
            gaps: vec![
                Gap { question: "who signs?".into(), sources: vec!["m2".into(), "m9".into()] },
                Gap { question: "unsourced".into(), sources: vec!["m9".into()] },
            ],
        };
        let d = ground(p, &chat());
        assert_eq!(d.cards.len(), 1, "{:?}", d.dropped);
        assert_eq!(d.cards[0].url.as_deref(), Some("https://files.example/v2"));
        let reasons: Vec<&str> = d.dropped.iter().map(|x| x.reason.as_str()).collect();
        assert_eq!(reasons.len(), 5);
        assert!(reasons[0].contains("cites no messages"));
        assert!(reasons[1].contains("does not exist"));
        assert!(reasons[2].contains("without a link"));
        assert!(reasons[3].contains("link not found"));
        assert!(reasons[4].contains("link not found"));
        assert_eq!(d.gaps.len(), 1);
        assert_eq!(d.gaps[0].sources, ["m2"]);
    }
}

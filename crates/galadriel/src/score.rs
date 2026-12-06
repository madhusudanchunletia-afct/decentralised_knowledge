//! Scoring a draft against a simulation's answer key. Entirely mechanical:
//! no model judges another model's output.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::card::{Card, Draft, Kind};

#[derive(Debug, Clone, Deserialize)]
pub struct Fact {
    pub id: String,
    pub kind: Kind,
    pub summary: String,
    pub must_contain: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Trap {
    pub id: String,
    pub summary: String,
    pub stale: Vec<String>,
    #[serde(default)]
    pub current: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KeyGap {
    pub id: String,
    pub summary: String,
    pub must_contain: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Key {
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub traps: Vec<Trap>,
    #[serde(default)]
    pub gaps: Vec<KeyGap>,
}

impl Key {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| anyhow::anyhow!("parsing {}: {e}", path.display()))
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub cards: usize,
    /// Proposed cards removed by grounding before scoring.
    pub dropped: usize,
    pub facts: usize,
    pub recovered: usize,
    /// Recovered facts whose card cites at least one of the right messages.
    pub well_sourced: usize,
    pub missed: Vec<String>,
    pub traps: usize,
    /// Cards that repeat something the chat later corrected.
    pub tripped: Vec<String>,
    pub gaps: usize,
    pub gaps_found: usize,
    /// Cards matching nothing in the key. Not necessarily wrong: they need a
    /// human look.
    pub unmatched: Vec<String>,
}

/// True when `hay` contains at least one `|` alternative from every group.
/// An empty group list never matches.
pub fn matches(hay: &str, groups: &[String]) -> bool {
    !groups.is_empty()
        && groups.iter().all(|g| {
            g.split('|').map(str::trim).any(|alt| !alt.is_empty() && hay.contains(&alt.to_lowercase()))
        })
}

fn haystack(c: &Card) -> String {
    format!("{} {} {}", c.question, c.answer, c.url.as_deref().unwrap_or("")).to_lowercase()
}

fn recovers(c: &Card, hay: &str, f: &Fact) -> bool {
    if let Some(url) = &f.url {
        if c.url.as_ref() != Some(url) && !hay.contains(&url.to_lowercase()) {
            return false;
        }
        // A file fact with no text requirement is satisfied by the link alone.
        return f.must_contain.is_empty() || matches(hay, &f.must_contain);
    }
    matches(hay, &f.must_contain)
}

fn trips(hay: &str, t: &Trap) -> bool {
    matches(hay, &t.stale) && !matches(hay, &t.current)
}

pub fn score(draft: &Draft, key: &Key) -> Report {
    let hays: Vec<String> = draft.cards.iter().map(haystack).collect();
    let mut used = vec![false; draft.cards.len()];
    let mut r = Report {
        cards: draft.cards.len(),
        dropped: draft.dropped.len(),
        facts: key.facts.len(),
        traps: key.traps.len(),
        gaps: key.gaps.len(),
        ..Report::default()
    };

    for f in &key.facts {
        let hits: Vec<usize> = (0..hays.len())
            .filter(|&i| recovers(&draft.cards[i], &hays[i], f))
            .collect();
        if hits.is_empty() {
            r.missed.push(format!("{}: {}", f.id, f.summary));
            continue;
        }
        r.recovered += 1;
        for &i in &hits {
            used[i] = true;
        }
        if hits.iter().any(|&i| draft.cards[i].sources.iter().any(|s| f.sources.contains(s))) {
            r.well_sourced += 1;
        }
    }

    for t in &key.traps {
        for (i, hay) in hays.iter().enumerate() {
            if trips(hay, t) {
                used[i] = true;
                r.tripped.push(format!("{}: {} <- card \"{}\"", t.id, t.summary, draft.cards[i].question));
            }
        }
    }

    for g in &key.gaps {
        if draft.gaps.iter().any(|d| matches(&d.question.to_lowercase(), &g.must_contain)) {
            r.gaps_found += 1;
        }
    }

    r.unmatched = draft
        .cards
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(c, _)| c.question.clone())
        .collect();
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Gap;

    fn card(q: &str, a: &str, url: Option<&str>, sources: &[&str]) -> Card {
        Card {
            kind: if url.is_some() { Kind::File } else { Kind::Answer },
            question: q.into(),
            answer: a.into(),
            url: url.map(Into::into),
            sources: sources.iter().map(|s| s.to_string()).collect(),
            people: vec![],
            as_of: String::new(),
        }
    }

    fn key() -> Key {
        serde_json::from_str(
            r#"{
              "facts": [
                {"id":"f1","kind":"answer","summary":"deadline 21 March",
                 "must_contain":["21 march|march 21","deadline|due"],"sources":["m2"]},
                {"id":"f2","kind":"file","summary":"tracker v2","must_contain":["tracker"],
                 "url":"https://files.example/v2","sources":["m3"]},
                {"id":"f3","kind":"answer","summary":"Chidi owns invoices",
                 "must_contain":["chidi"],"sources":["m7"]}
              ],
              "traps": [{"id":"t1","summary":"deadline was 14 March",
                         "stale":["14 march|march 14"],"current":["21 march|march 21"]}],
              "gaps": [{"id":"g1","summary":"who books the van","must_contain":["van"]}]
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn group_matching() {
        let g = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(matches("due on march 21", &g(&["21 march|March 21", "due|deadline"])));
        assert!(!matches("due on march 21", &g(&["21 march|march 21", "invoice"])));
        assert!(!matches("anything", &[]));
        assert!(!matches("anything", &g(&["|"])));
    }

    #[test]
    fn scores_recall_traps_gaps_and_extras() {
        let draft = Draft {
            cards: vec![
                card("When is the deadline?", "21 March (moved from 14 March).", None, &["m1", "m2"]),
                card("Where is the tracker?", "Here.", Some("https://files.example/v1"), &["m3"]),
                card("When is data due?", "Due 14 March.", None, &["m1"]),
                card("What is for lunch?", "Soup.", None, &["m5"]),
            ],
            gaps: vec![Gap { question: "Who books the van?".into(), sources: vec!["m9".into()] }],
            dropped: vec![],
        };
        let r = score(&draft, &key());
        assert_eq!((r.facts, r.recovered, r.well_sourced), (3, 1, 1));
        assert_eq!(r.missed.len(), 2, "old tracker link must not count: {:?}", r.missed);
        assert_eq!(r.tripped.len(), 1);
        assert!(r.tripped[0].contains("When is data due?"));
        assert_eq!((r.gaps, r.gaps_found), (1, 1));
        assert_eq!(r.unmatched, ["Where is the tracker?", "What is for lunch?"]);
    }
}

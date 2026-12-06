//! IRC line format, including IRCv3 message tags.

use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub nick: String,
    pub user: Option<String>,
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    /// Tag values are unescaped; a tag with no value has an empty string.
    pub tags: Vec<(String, String)>,
    pub source: Option<Source>,
    /// Always upper-case.
    pub command: String,
    pub params: Vec<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("empty line")]
    Empty,
    #[error("line has no command")]
    NoCommand,
}

impl Message {
    pub fn new<I, S>(command: &str, params: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Message {
            tags: Vec::new(),
            source: None,
            command: command.to_ascii_uppercase(),
            params: params.into_iter().map(Into::into).collect(),
        }
    }

    pub fn privmsg(target: &str, text: &str) -> Self {
        Self::new("PRIVMSG", [target, text])
    }

    pub fn notice(target: &str, text: &str) -> Self {
        Self::new("NOTICE", [target, text])
    }

    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn nick(&self) -> Option<&str> {
        self.source.as_ref().map(|s| s.nick.as_str())
    }

    pub fn param(&self, i: usize) -> Option<&str> {
        self.params.get(i).map(String::as_str)
    }

    pub fn parse(line: &str) -> Result<Self, ParseError> {
        let mut rest = line.trim_end_matches(['\r', '\n']).trim_start_matches(' ');
        if rest.is_empty() {
            return Err(ParseError::Empty);
        }

        let mut tags = Vec::new();
        if let Some(stripped) = rest.strip_prefix('@') {
            let (raw, tail) = stripped.split_once(' ').ok_or(ParseError::NoCommand)?;
            for item in raw.split(';').filter(|s| !s.is_empty()) {
                let (k, v) = item.split_once('=').unwrap_or((item, ""));
                tags.push((k.to_string(), unescape_tag(v)));
            }
            rest = tail.trim_start_matches(' ');
        }

        let mut source = None;
        if let Some(stripped) = rest.strip_prefix(':') {
            let (raw, tail) = stripped.split_once(' ').ok_or(ParseError::NoCommand)?;
            source = Some(parse_source(raw));
            rest = tail.trim_start_matches(' ');
        }

        let (command, mut rest) = match rest.split_once(' ') {
            Some((c, r)) => (c, r),
            None => (rest, ""),
        };
        if command.is_empty() {
            return Err(ParseError::NoCommand);
        }

        let mut params = Vec::new();
        loop {
            rest = rest.trim_start_matches(' ');
            if rest.is_empty() {
                break;
            }
            if let Some(trailing) = rest.strip_prefix(':') {
                params.push(trailing.to_string());
                break;
            }
            match rest.split_once(' ') {
                Some((p, r)) => {
                    params.push(p.to_string());
                    rest = r;
                }
                None => {
                    params.push(rest.to_string());
                    break;
                }
            }
        }

        Ok(Message {
            tags,
            source,
            command: command.to_ascii_uppercase(),
            params,
        })
    }

    /// Wire form without the trailing CRLF. CR, LF and NUL are removed from
    /// every field, so text taken from other users cannot inject extra lines.
    pub fn to_line(&self) -> String {
        let mut out = String::new();
        if !self.tags.is_empty() {
            out.push('@');
            for (i, (k, v)) in self.tags.iter().enumerate() {
                if i > 0 {
                    out.push(';');
                }
                out.push_str(&clean(k).replace([' ', ';', '='], ""));
                if !v.is_empty() {
                    out.push('=');
                    out.push_str(&escape_tag(v));
                }
            }
            out.push(' ');
        }
        if let Some(s) = &self.source {
            let _ = write!(out, ":{}", clean(&s.nick).replace(' ', ""));
            if let Some(u) = &s.user {
                let _ = write!(out, "!{}", clean(u).replace(' ', ""));
            }
            if let Some(h) = &s.host {
                let _ = write!(out, "@{}", clean(h).replace(' ', ""));
            }
            out.push(' ');
        }
        out.push_str(&clean(&self.command).replace(' ', ""));
        let last = self.params.len().saturating_sub(1);
        for (i, p) in self.params.iter().enumerate() {
            let p = clean(p);
            out.push(' ');
            if i == last {
                if p.is_empty() || p.contains(' ') || p.starts_with(':') {
                    out.push(':');
                }
                out.push_str(&p);
            } else {
                // A middle parameter cannot contain spaces or start with ':'.
                let p = p.replace(' ', "");
                out.push_str(p.trim_start_matches(':'));
            }
        }
        out
    }
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')).collect()
}

fn parse_source(raw: &str) -> Source {
    let (rest, host) = match raw.split_once('@') {
        Some((r, h)) => (r, Some(h.to_string())),
        None => (raw, None),
    };
    let (nick, user) = match rest.split_once('!') {
        Some((n, u)) => (n, Some(u.to_string())),
        None => (rest, None),
    };
    Source {
        nick: nick.to_string(),
        user,
        host,
    }
}

fn unescape_tag(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape_tag(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            ';' => out.push_str("\\:"),
            ' ' => out.push_str("\\s"),
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tagged_privmsg() {
        let m = Message::parse(
            "@time=2026-12-01T14:03:00.000Z;msgid=abc;account=alice;+draft/x=a\\sb\\:c;bot \
             :alice!a@host PRIVMSG #rust :hello  world :)\r\n",
        )
        .unwrap();
        assert_eq!(m.command, "PRIVMSG");
        assert_eq!(m.params, vec!["#rust", "hello  world :)"]);
        assert_eq!(m.tag("msgid"), Some("abc"));
        assert_eq!(m.tag("+draft/x"), Some("a b;c"));
        assert_eq!(m.tag("bot"), Some(""));
        assert_eq!(m.tag("missing"), None);
        let s = m.source.unwrap();
        assert_eq!((s.nick.as_str(), s.user.as_deref(), s.host.as_deref()),
                   ("alice", Some("a"), Some("host")));
    }

    #[test]
    fn parses_numerics_and_bare_commands() {
        let m = Message::parse(":irc.example 001 me :Welcome").unwrap();
        assert_eq!(m.command, "001");
        assert_eq!(m.nick(), Some("irc.example"));
        let m = Message::parse("ping abc").unwrap();
        assert_eq!((m.command.as_str(), m.param(0)), ("PING", Some("abc")));
        let m = Message::parse("PRIVMSG #a :").unwrap();
        assert_eq!(m.params, vec!["#a", ""]);
        assert_eq!(Message::parse("\r\n"), Err(ParseError::Empty));
        assert_eq!(Message::parse("@a=b"), Err(ParseError::NoCommand));
        assert_eq!(Message::parse(":src"), Err(ParseError::NoCommand));
    }

    #[test]
    fn round_trips() {
        for line in [
            "@a=b\\sc;d :n!u@h PRIVMSG #c :two words",
            "PING token",
            "PRIVMSG #c ::leading colon",
            "TOPIC #c :",
            ":n JOIN #c",
        ] {
            assert_eq!(Message::parse(line).unwrap().to_line(), line);
        }
    }

    #[test]
    fn serialising_cannot_inject_lines() {
        let m = Message::privmsg("#c\r\nQUIT", "hi\r\nJOIN #evil\0");
        assert_eq!(m.to_line(), "PRIVMSG #cQUIT :hiJOIN #evil");
        let m = Message::new("MODE", ["a b", ":x", "last"]);
        assert_eq!(m.to_line(), "MODE ab x last");
    }
}

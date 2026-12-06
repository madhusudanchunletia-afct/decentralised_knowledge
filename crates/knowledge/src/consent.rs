//! The rules for what may be stored. Kept as pure functions so the policy
//! can be read, tested and argued about without running anything.

use serde::{Deserialize, Serialize};

/// Per-channel settings, chosen by the community's operators. A channel with
/// no policy is never indexed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPolicy {
    /// Whether messages may be stored and indexed at all. Off by default.
    #[serde(default)]
    pub index: bool,
    /// Messages older than this are deleted. `None` keeps them until removed.
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// Whether messages from other bots are stored.
    #[serde(default)]
    pub index_bots: bool,
}

/// Who a message belongs to, for opt-out and deletion.
///
/// A services account is verified by the network; a bare nickname is not, and
/// anyone can take an unregistered one. The two never match each other, so a
/// person using someone's nick without being logged in cannot opt out or
/// delete the history of the logged-in account holder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Identity {
    Account(String),
    Nick(String),
}

impl Identity {
    pub fn new(nick: &str, account: Option<&str>) -> Self {
        match account {
            Some(a) if !a.is_empty() && a != "*" => Identity::Account(a.to_ascii_lowercase()),
            _ => Identity::Nick(nick.to_ascii_lowercase()),
        }
    }

    /// Stable key used in the opt-out and notification tables.
    pub fn key(&self) -> String {
        match self {
            Identity::Account(a) => format!("a:{a}"),
            Identity::Nick(n) => format!("n:{n}"),
        }
    }

    pub fn is_verified(&self) -> bool {
        matches!(self, Identity::Account(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The community has not enabled indexing for this channel.
    ChannelNotIndexed,
    /// The author has opted out.
    OptedOut,
    /// The message starts with the `[off]` no-log marker.
    OffTheRecord,
    /// The author is a bot and the channel does not index bots.
    FromBot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Store,
    Skip(SkipReason),
}

/// Messages starting with this are never stored, a convention borrowed from
/// public IRC loggers.
pub const OFF_THE_RECORD: &str = "[off]";

pub fn is_off_the_record(text: &str) -> bool {
    text.trim_start()
        .get(..OFF_THE_RECORD.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(OFF_THE_RECORD))
}

/// Decide whether one channel message may be stored. Every condition must
/// hold; the default answer is no.
pub fn decide(
    policy: Option<&ChannelPolicy>,
    author_opted_out: bool,
    author_is_bot: bool,
    text: &str,
) -> Decision {
    let Some(policy) = policy.filter(|p| p.index) else {
        return Decision::Skip(SkipReason::ChannelNotIndexed);
    };
    if author_opted_out {
        return Decision::Skip(SkipReason::OptedOut);
    }
    if is_off_the_record(text) {
        return Decision::Skip(SkipReason::OffTheRecord);
    }
    if author_is_bot && !policy.index_bots {
        return Decision::Skip(SkipReason::FromBot);
    }
    Decision::Store
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> ChannelPolicy {
        ChannelPolicy { index: true, retention_days: None, index_bots: false }
    }

    #[test]
    fn default_is_not_to_store() {
        use Decision::*;
        use SkipReason::*;
        assert_eq!(decide(None, false, false, "hi"), Skip(ChannelNotIndexed));
        let off = ChannelPolicy { index: false, ..on() };
        assert_eq!(decide(Some(&off), false, false, "hi"), Skip(ChannelNotIndexed));
        assert_eq!(decide(Some(&on()), false, false, "hi"), Store);
        assert_eq!(decide(Some(&on()), true, false, "hi"), Skip(OptedOut));
        assert_eq!(decide(Some(&on()), false, false, " [OFF] secret"), Skip(OffTheRecord));
        assert_eq!(decide(Some(&on()), false, true, "beep"), Skip(FromBot));
        let bots = ChannelPolicy { index_bots: true, ..on() };
        assert_eq!(decide(Some(&bots), false, true, "beep"), Store);
    }

    #[test]
    fn nick_and_account_identities_never_collide() {
        let account = Identity::new("Alice", Some("Alice"));
        let nick = Identity::new("Alice", None);
        assert_ne!(account, nick);
        assert_ne!(account.key(), nick.key());
        assert_eq!(Identity::new("Alice", Some("*")), nick);
        assert_eq!(Identity::new("ALICE", None), nick);
    }
}

//! A community-local knowledge store: authorised messages, their provenance,
//! keyword search, and the consent rules that decide what may be kept.
//!
//! Nothing here talks to a network or to an AI provider.

pub mod consent;
pub mod store;

pub use consent::{decide, ChannelPolicy, Decision, Identity, SkipReason};
pub use store::{ChatMessage, Error, Hit, Kind, Stats, Store, Stored};

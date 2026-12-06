//! IRC protocol and transport. No knowledge, storage or AI concerns live here.

pub mod conn;
pub mod proto;

pub use conn::{Config, Connection, Error, Sasl};
pub use proto::{Message, ParseError, Source};

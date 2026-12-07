//! The running Google Chat app: configuration, the event loop and a
//! credential check.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde::Deserialize;

use crate::app::{format_ts, Chat, Galadriel, Settings};
use crate::gemini::{self, Gemini};
use crate::google::{self, Google, ServiceAccount};
use crate::store::CardStore;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// SQLite file holding cards and per-space bookkeeping.
    pub database: PathBuf,
    /// Service account key file (JSON) for the Chat app's Cloud project.
    pub service_account_key: PathBuf,
    /// Pub/Sub subscription the app's events arrive on:
    /// `projects/<project>/subscriptions/<name>`.
    pub subscription: String,
    /// Gemini model used to draft cards. Without it, nothing is drafted.
    pub gemini_model: Option<String>,
    /// The app's display name, as configured in Google Chat.
    #[serde(default = "default_name")]
    pub name: String,
    /// How often each space is checked for new messages.
    #[serde(default = "default_sync_minutes")]
    pub sync_minutes: u64,
    #[serde(default = "default_window")]
    pub window_days: i64,
    #[serde(default = "default_min_new")]
    pub min_new_messages: usize,
    #[serde(default = "default_max_cards")]
    pub max_cards_per_sync: usize,
}

fn default_name() -> String {
    "Galadriel".into()
}
fn default_sync_minutes() -> u64 {
    60
}
fn default_window() -> i64 {
    14
}
fn default_min_new() -> usize {
    10
}
fn default_max_cards() -> usize {
    5
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading configuration {}", path.display()))?;
        toml::from_str(&raw).with_context(|| format!("parsing configuration {}", path.display()))
    }
}

fn now() -> String {
    format_ts(time::OffsetDateTime::now_utc())
}

pub fn serve(config: &Path) -> anyhow::Result<()> {
    let cfg = Config::load(config)?;
    let google = Google::new(ServiceAccount::load(&cfg.service_account_key)?);
    let drafter = match &cfg.gemini_model {
        Some(model) if std::env::var(gemini::KEY_ENV).is_ok() => Some(Gemini { model: model.clone() }),
        Some(_) => {
            tracing::warn!("{} is not set: cards will not be drafted", gemini::KEY_ENV);
            None
        }
        None => {
            tracing::warn!("no gemini_model configured: cards will not be drafted");
            None
        }
    };
    let mut app = Galadriel {
        store: CardStore::open(&cfg.database)
            .with_context(|| format!("opening database {}", cfg.database.display()))?,
        chat: google,
        drafter,
        settings: Settings {
            name: cfg.name.clone(),
            window_days: cfg.window_days,
            min_new_messages: cfg.min_new_messages,
            max_cards_per_sync: cfg.max_cards_per_sync,
        },
    };

    let every = Duration::from_secs(cfg.sync_minutes.max(1) * 60);
    let mut next_sync = Instant::now() + every;
    let mut backoff = Duration::from_secs(2);
    tracing::info!(subscription = %cfg.subscription, "listening for Google Chat events");

    loop {
        match app.chat.pull(&cfg.subscription, 20) {
            Ok(received) => {
                backoff = Duration::from_secs(2);
                let mut acks = Vec::new();
                for (ack, payload) in received {
                    match google::to_event(&payload) {
                        Some(event) => {
                            if let Err(e) = app.handle(event, &now()) {
                                tracing::error!("handling an event failed: {e:#}");
                            }
                        }
                        None => tracing::debug!("ignoring an event of an unhandled type"),
                    }
                    // Acknowledge even after a failure, so one bad event
                    // cannot be redelivered for ever.
                    acks.push(ack);
                }
                if let Err(e) = app.chat.acknowledge(&cfg.subscription, &acks) {
                    tracing::warn!("acknowledging events failed: {e:#}");
                }
            }
            Err(e) => {
                tracing::warn!("waiting for events failed: {e:#}; retrying in {}s", backoff.as_secs());
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(300));
            }
        }

        if Instant::now() >= next_sync {
            next_sync = Instant::now() + every;
            for space in app.store.active_spaces()? {
                match app.sync(&space, &now(), false) {
                    Ok(r) => tracing::info!(
                        %space, new = r.new_messages, drafted = r.drafted, posted = r.posted,
                        skipped = r.skipped.unwrap_or("-"), "sync"
                    ),
                    Err(e) => tracing::error!(%space, "sync failed: {e:#}"),
                }
            }
        }
    }
}

/// Try each credential and permission the app needs, one at a time, so a
/// setup problem shows up as a named step and Google's own explanation.
pub fn doctor(config: &Path) -> anyhow::Result<()> {
    let cfg = Config::load(config)?;
    println!("configuration        ok ({})", config.display());

    let account = match ServiceAccount::load(&cfg.service_account_key) {
        Ok(a) => {
            println!("service account key  ok ({})", a.client_email);
            a
        }
        Err(e) => {
            println!("service account key  FAILED: {e:#}");
            return Ok(());
        }
    };
    let google = Google::new(account);
    let step = |name: &str, result: anyhow::Result<String>| match result {
        Ok(detail) => println!("{name:<20} ok{detail}"),
        Err(e) => println!("{name:<20} FAILED: {e:#}"),
    };

    step("send messages", google.token(google::SCOPE_BOT).map(|_| String::new()));
    step(
        "read all messages",
        google.token(google::SCOPE_READ).map(|_| {
            " (token issued; reading still needs the administrator's approval of this scope)".to_string()
        }),
    );
    step(
        "receive events",
        google
            .pull_nowait(&cfg.subscription)
            .map(|n| format!(" ({n} event(s) waiting on {})", cfg.subscription)),
    );
    let store = CardStore::open(&cfg.database);
    step(
        "database",
        store.as_ref().map(|_| format!(" ({})", cfg.database.display())).map_err(|e| anyhow::anyhow!("{e}")),
    );
    if let Ok(store) = &store {
        for space in store.active_spaces().unwrap_or_default() {
            step(
                &format!("read {space}"),
                google
                    .list_messages(&space, &crate::app::days_before(&now(), 1))
                    .map(|m| format!(" ({} message(s) in the last day)", m.len())),
            );
        }
    }
    match (&cfg.gemini_model, std::env::var(gemini::KEY_ENV).is_ok()) {
        (None, _) => println!("{:<20} not configured (gemini_model)", "drafting model"),
        (Some(_), false) => println!("{:<20} FAILED: {} is not set", "drafting model", gemini::KEY_ENV),
        (Some(model), true) => step("drafting model", gemini::ping(model).map(|_| format!(" ({model})"))),
    }
    Ok(())
}

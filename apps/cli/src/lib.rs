//! Wiring: configuration, the connect/reconnect loop, and one bot session.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use oc_irc::{Connection, Message};
use oc_knowledge::{ChannelPolicy, Store};
use oc_librarian::Librarian;
use serde::Deserialize;

/// Environment variable holding the bot's SASL password. Secrets do not
/// belong in the configuration file.
pub const PASSWORD_ENV: &str = "OC_SASL_PASSWORD";

const RETENTION_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Gap between lines of a multi-line reply, to stay under flood limits.
const LINE_PACING: Duration = Duration::from_millis(400);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    /// A name for the IRC network, used to scope everything stored.
    pub network: String,
    pub database: PathBuf,
    pub server: Server,
    pub bot: Bot,
    /// Channels to join. Only those with `index = true` are stored.
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelPolicy>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "yes")]
    pub tls: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bot {
    pub nick: String,
    #[serde(default = "default_realname")]
    pub realname: String,
    /// Services account to log in to; the password comes from `OC_SASL_PASSWORD`.
    pub account: Option<String>,
}

fn default_port() -> u16 {
    6697
}
fn yes() -> bool {
    true
}
fn default_realname() -> String {
    "Community librarian bot".into()
}

impl AppConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading configuration {}", path.display()))?;
        toml::from_str(&raw).with_context(|| format!("parsing configuration {}", path.display()))
    }

    pub fn open_store(&self) -> anyhow::Result<Store> {
        Store::open(&self.database)
            .with_context(|| format!("opening database {}", self.database.display()))
    }

    pub fn librarian(&self) -> anyhow::Result<Librarian> {
        Ok(Librarian::new(
            self.open_store()?,
            self.network.clone(),
            self.channels.iter().map(|(k, v)| (k.clone(), v.clone())),
        ))
    }

    pub fn irc(&self) -> anyhow::Result<oc_irc::Config> {
        let sasl = match &self.bot.account {
            Some(account) => Some(oc_irc::Sasl {
                account: account.clone(),
                password: std::env::var(PASSWORD_ENV)
                    .with_context(|| format!("bot.account is set, so {PASSWORD_ENV} must be too"))?,
            }),
            None => None,
        };
        Ok(oc_irc::Config {
            host: self.server.host.clone(),
            port: self.server.port,
            tls: self.server.tls,
            nick: self.bot.nick.clone(),
            username: self.bot.nick.clone(),
            realname: self.bot.realname.clone(),
            sasl,
            idle: Duration::from_secs(180),
        })
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Run the bot on a registered connection until it fails or closes.
pub async fn session(conn: &mut Connection, librarian: &Librarian) -> anyhow::Result<()> {
    // Mark ourselves as a bot where the network has a mode for it.
    if let Some(mode) = conn.isupport("BOT").filter(|m| !m.is_empty()) {
        let (nick, mode) = (conn.nick().to_string(), format!("+{mode}"));
        conn.send(&Message::new("MODE", [nick, mode])).await?;
    }
    for channel in librarian.channels() {
        conn.send(&Message::new("JOIN", [channel])).await?;
    }

    let mut retention = tokio::time::interval(RETENTION_INTERVAL);
    loop {
        tokio::select! {
            msg = conn.next() => {
                let msg = msg?;
                let replies = librarian.handle(conn.nick(), &msg, now_ms())?;
                for (i, reply) in replies.iter().enumerate() {
                    if i > 0 {
                        tokio::time::sleep(LINE_PACING).await;
                    }
                    conn.send(reply).await?;
                }
            }
            _ = retention.tick() => {
                let removed = librarian.apply_retention(now_ms())?;
                if removed > 0 {
                    tracing::info!(removed, "retention: deleted expired messages");
                }
            }
        }
    }
}

/// Connect, run, and reconnect with backoff until interrupted.
pub async fn run(cfg: &AppConfig) -> anyhow::Result<()> {
    let librarian = cfg.librarian()?;
    let irc = cfg.irc()?;
    let mut backoff = Duration::from_secs(2);

    loop {
        let started = Instant::now();
        tracing::info!(host = %irc.host, port = irc.port, tls = irc.tls, "connecting");
        let attempt = async {
            let mut conn = Connection::connect(&irc).await?;
            tracing::info!(nick = conn.nick(), "registered");
            tokio::select! {
                r = session(&mut conn, &librarian) => r,
                _ = tokio::signal::ctrl_c() => {
                    let _ = conn.send(&Message::new("QUIT", ["shutting down"])).await;
                    Ok(())
                }
            }
        };
        match attempt.await {
            Ok(()) => return Ok(()),
            // Wrong credentials will not fix themselves; do not hammer the server.
            Err(e) if matches!(e.downcast_ref(), Some(oc_irc::Error::Sasl(_))) => return Err(e),
            Err(e) => tracing::warn!("disconnected: {e}"),
        }
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(2);
        }
        tracing::info!("reconnecting in {}s", backoff.as_secs());
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {}
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
        backoff = (backoff * 2).min(Duration::from_secs(300));
    }
}

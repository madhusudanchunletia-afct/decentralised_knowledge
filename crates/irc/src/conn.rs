//! A single IRC connection: TLS, capability negotiation, SASL PLAIN,
//! registration and keep-alive. Reconnecting is the caller's job.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::proto::Message;

/// Longest line we accept: 8191 bytes of tags plus 512 of message, rounded up.
const MAX_LINE: u64 = 16 * 1024;
const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(60);
const MOTD_GRACE: Duration = Duration::from_secs(10);

/// Capabilities requested when the server offers them.
const WANTED_CAPS: &[&str] = &[
    "server-time",
    "message-tags",
    "account-tag",
    "draft/message-redaction",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("tls: {0}")]
    Tls(String),
    #[error("connection closed by server")]
    Closed,
    #[error("timed out {0}")]
    Timeout(&'static str),
    #[error("server refused registration: {0}")]
    Refused(String),
    #[error("SASL authentication failed: {0}")]
    Sasl(String),
}

#[derive(Debug, Clone)]
pub struct Sasl {
    pub account: String,
    pub password: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub nick: String,
    pub username: String,
    pub realname: String,
    pub sasl: Option<Sasl>,
    /// Silence after which we PING the server; twice this and we give up.
    pub idle: Duration,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

pub struct Connection {
    reader: BufReader<tokio::io::ReadHalf<Box<dyn Stream>>>,
    writer: tokio::io::WriteHalf<Box<dyn Stream>>,
    nick: String,
    caps: HashSet<String>,
    isupport: HashMap<String, String>,
    idle: Duration,
    ping_outstanding: bool,
    buf: Vec<u8>,
    discarding: bool,
    out: Vec<u8>,
}

impl Connection {
    /// Open the socket (with TLS if configured) and complete registration.
    pub async fn connect(cfg: &Config) -> Result<Self, Error> {
        let tcp = timeout(
            REGISTRATION_TIMEOUT,
            TcpStream::connect((cfg.host.as_str(), cfg.port)),
        )
        .await
        .map_err(|_| Error::Timeout("connecting"))??;
        let _ = tcp.set_nodelay(true);

        if cfg.tls {
            let roots = tokio_rustls::rustls::RootCertStore::from_iter(
                webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
            );
            let tls = tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
                tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Tls(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
            let name = rustls_pki_types::ServerName::try_from(cfg.host.clone())
                .map_err(|e| Error::Tls(e.to_string()))?;
            let stream = tokio_rustls::TlsConnector::from(Arc::new(tls))
                .connect(name, tcp)
                .await
                .map_err(|e| Error::Tls(e.to_string()))?;
            Self::over(stream, cfg).await
        } else {
            Self::over(tcp, cfg).await
        }
    }

    /// Register over an already-open stream.
    pub async fn over<S>(stream: S, cfg: &Config) -> Result<Self, Error>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let boxed: Box<dyn Stream> = Box::new(stream);
        let (r, w) = tokio::io::split(boxed);
        let mut conn = Connection {
            reader: BufReader::new(r),
            writer: w,
            nick: cfg.nick.clone(),
            caps: HashSet::new(),
            isupport: HashMap::new(),
            idle: cfg.idle,
            ping_outstanding: false,
            buf: Vec::new(),
            discarding: false,
            out: Vec::new(),
        };
        timeout(REGISTRATION_TIMEOUT, conn.register(cfg))
            .await
            .map_err(|_| Error::Timeout("registering"))??;
        Ok(conn)
    }

    /// Our current nickname, as the server knows it.
    pub fn nick(&self) -> &str {
        &self.nick
    }

    pub fn has_cap(&self, cap: &str) -> bool {
        self.caps.contains(cap)
    }

    /// An `RPL_ISUPPORT` token, e.g. `isupport("BOT")`.
    pub fn isupport(&self, key: &str) -> Option<&str> {
        self.isupport.get(key).map(String::as_str)
    }

    /// Queue a message and write it out.
    ///
    /// Cancel-safe: if the future is dropped part-way, the unwritten bytes
    /// stay queued and go out with the next `send` or `next`.
    pub async fn send(&mut self, msg: &Message) -> Result<(), Error> {
        let line = msg.to_line();
        tracing::trace!(target: "irc::out", "{}", redact(&line));
        self.out.extend_from_slice(line.as_bytes());
        self.out.extend_from_slice(b"\r\n");
        self.flush().await
    }

    async fn flush(&mut self) -> Result<(), Error> {
        while !self.out.is_empty() {
            let n = self.writer.write(&self.out).await?;
            if n == 0 {
                return Err(Error::Closed);
            }
            self.out.drain(..n);
        }
        self.writer.flush().await?;
        Ok(())
    }

    /// The next message from the server. PINGs are answered here and never
    /// returned. Fails if the server goes quiet for two idle periods.
    ///
    /// Cancel-safe, so it can be one arm of a `tokio::select!`.
    pub async fn next(&mut self) -> Result<Message, Error> {
        loop {
            self.flush().await?;
            match timeout(self.idle, self.read_message()).await {
                Ok(msg) => {
                    let msg = msg?;
                    self.ping_outstanding = false;
                    if self.observe(&msg).await? {
                        continue;
                    }
                    return Ok(msg);
                }
                Err(_) if self.ping_outstanding => return Err(Error::Timeout("waiting for server")),
                Err(_) => {
                    self.ping_outstanding = true;
                    self.send(&Message::new("PING", ["keepalive"])).await?;
                }
            }
        }
    }

    /// Cancel-safe: a partial line survives in `self.buf` if the caller's
    /// timeout fires mid-read.
    async fn read_message(&mut self) -> Result<Message, Error> {
        loop {
            let room = MAX_LINE.saturating_sub(self.buf.len() as u64).max(1);
            let n = (&mut self.reader)
                .take(room)
                .read_until(b'\n', &mut self.buf)
                .await?;
            if n == 0 {
                return Err(Error::Closed);
            }
            if self.buf.last() != Some(&b'\n') {
                if self.buf.len() as u64 >= MAX_LINE {
                    // Over-long line: drop it, including whatever follows
                    // up to the next newline.
                    self.buf.clear();
                    self.discarding = true;
                }
                continue;
            }
            let raw = std::mem::take(&mut self.buf);
            if std::mem::take(&mut self.discarding) {
                continue;
            }
            let line = String::from_utf8_lossy(&raw);
            tracing::trace!(target: "irc::in", "{}", line.trim_end());
            match Message::parse(&line) {
                Ok(m) => return Ok(m),
                Err(e) => tracing::debug!("ignoring unparsable line: {e}"),
            }
        }
    }

    /// Track connection state. Returns true when the message was fully
    /// handled here and should not be passed on.
    async fn observe(&mut self, msg: &Message) -> Result<bool, Error> {
        match msg.command.as_str() {
            "PING" => {
                let reply = Message::new("PONG", msg.params.iter().cloned());
                self.send(&reply).await?;
                Ok(true)
            }
            "PONG" => Ok(true),
            "005" => {
                // First param is our nick, last is the human-readable trailer.
                let end = msg.params.len().saturating_sub(1);
                for token in msg.params.iter().take(end).skip(1) {
                    match token.strip_prefix('-') {
                        Some(removed) => {
                            self.isupport.remove(removed);
                        }
                        None => {
                            let (k, v) = token.split_once('=').unwrap_or((token, ""));
                            self.isupport.insert(k.to_string(), v.to_string());
                        }
                    }
                }
                Ok(false)
            }
            "NICK" => {
                if msg.nick().is_some_and(|n| n.eq_ignore_ascii_case(&self.nick)) {
                    if let Some(new) = msg.param(0) {
                        self.nick = new.to_string();
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    async fn register(&mut self, cfg: &Config) -> Result<(), Error> {
        self.send(&Message::new("CAP", ["LS", "302"])).await?;
        self.send(&Message::new("NICK", [cfg.nick.as_str()])).await?;
        self.send(&Message::new(
            "USER",
            [cfg.username.as_str(), "0", "*", cfg.realname.as_str()],
        ))
        .await?;

        let mut offered: HashSet<String> = HashSet::new();
        let mut cap_ended = false;
        let mut welcomed = false;

        loop {
            // After the welcome, wait for the end of the MOTD so that all
            // ISUPPORT tokens are in, but do not hang on servers that omit it.
            let msg = if welcomed {
                match timeout(MOTD_GRACE, self.read_message()).await {
                    Ok(m) => m?,
                    Err(_) => return Ok(()),
                }
            } else {
                self.read_message().await?
            };
            if self.observe(&msg).await? {
                continue;
            }

            match msg.command.as_str() {
                "CAP" => match msg.param(1) {
                    Some("LS") => {
                        let more = msg.params.len() > 3 && msg.param(2) == Some("*");
                        let list = msg.params.last().map(String::as_str).unwrap_or("");
                        offered.extend(
                            list.split(' ')
                                .filter(|c| !c.is_empty())
                                .map(|c| c.split('=').next().unwrap_or(c).to_string()),
                        );
                        if more {
                            continue;
                        }
                        let mut want: Vec<&str> = WANTED_CAPS
                            .iter()
                            .copied()
                            .filter(|c| offered.contains(*c))
                            .collect();
                        if cfg.sasl.is_some() {
                            if !offered.contains("sasl") {
                                return Err(Error::Sasl("server does not offer SASL".into()));
                            }
                            want.push("sasl");
                        }
                        if want.is_empty() {
                            self.end_cap(&mut cap_ended).await?;
                        } else {
                            self.send(&Message::new("CAP", ["REQ", &want.join(" ")])).await?;
                        }
                    }
                    Some("ACK") => {
                        let list = msg.params.last().map(String::as_str).unwrap_or("");
                        self.caps
                            .extend(list.split(' ').filter(|c| !c.is_empty()).map(String::from));
                        if cfg.sasl.is_some() && self.caps.contains("sasl") {
                            self.send(&Message::new("AUTHENTICATE", ["PLAIN"])).await?;
                        } else {
                            self.end_cap(&mut cap_ended).await?;
                        }
                    }
                    Some("NAK") => {
                        if cfg.sasl.is_some() {
                            return Err(Error::Sasl("server rejected capability request".into()));
                        }
                        self.end_cap(&mut cap_ended).await?;
                    }
                    _ => {}
                },
                "AUTHENTICATE" if msg.param(0) == Some("+") => {
                    if let Some(sasl) = &cfg.sasl {
                        let raw = format!("{0}\0{0}\0{1}", sasl.account, sasl.password);
                        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
                        for chunk in b64.as_bytes().chunks(400) {
                            let chunk = std::str::from_utf8(chunk).unwrap_or("");
                            self.send(&Message::new("AUTHENTICATE", [chunk])).await?;
                        }
                        if b64.len() % 400 == 0 {
                            self.send(&Message::new("AUTHENTICATE", ["+"])).await?;
                        }
                    }
                }
                "903" => self.end_cap(&mut cap_ended).await?,
                "902" | "904" | "905" | "906" | "908" => {
                    return Err(Error::Sasl(msg.params.last().cloned().unwrap_or_default()));
                }
                "433" | "436" | "437" if !welcomed => {
                    self.nick.push('_');
                    let nick = self.nick.clone();
                    self.send(&Message::new("NICK", [nick.as_str()])).await?;
                }
                "001" => {
                    // A server without capability support answers straight away.
                    welcomed = true;
                    if let Some(n) = msg.param(0) {
                        self.nick = n.to_string();
                    }
                }
                "376" | "422" if welcomed => return Ok(()),
                "432" | "464" | "465" | "ERROR" => {
                    return Err(Error::Refused(msg.params.last().cloned().unwrap_or_default()));
                }
                _ => {}
            }
        }
    }

    async fn end_cap(&mut self, ended: &mut bool) -> Result<(), Error> {
        if !*ended {
            *ended = true;
            self.send(&Message::new("CAP", ["END"])).await?;
        }
        Ok(())
    }
}

/// Keep credentials out of trace logs.
fn redact(line: &str) -> &str {
    if line.starts_with("AUTHENTICATE ") {
        "AUTHENTICATE <redacted>"
    } else if line.starts_with("PASS ") {
        "PASS <redacted>"
    } else {
        line
    }
}

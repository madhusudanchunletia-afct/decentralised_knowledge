//! End to end over a real socket: registration, capability negotiation, bot
//! mode, disclosure, storage, search and keep-alive against a scripted server.

use std::time::Duration;

use oc_irc::{Config, Connection};
use oc_knowledge::{ChannelPolicy, Store};
use oc_librarian::Librarian;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

struct Server {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
}

impl Server {
    async fn send(&mut self, line: &str) {
        self.w.write_all(format!("{line}\r\n").as_bytes()).await.unwrap();
    }

    /// Read lines until one starts with `prefix`; return it.
    async fn expect(&mut self, prefix: &str) -> String {
        let wait = async {
            loop {
                let mut line = String::new();
                let n = self.r.read_line(&mut line).await.unwrap();
                assert!(n > 0, "client closed while waiting for {prefix:?}");
                if line.starts_with(prefix) {
                    return line.trim_end().to_string();
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {prefix:?}"))
    }
}

async fn script(stream: TcpStream) {
    let (r, w) = stream.into_split();
    let mut s = Server { r: BufReader::new(r), w };

    s.expect("CAP LS 302").await;
    s.expect("NICK librarian").await;
    // The nick is taken; the client should pick another.
    s.send(":srv 433 * librarian :Nickname is already in use").await;
    s.expect("NICK librarian_").await;
    s.send(":srv CAP * LS * :server-time account-tag sasl=PLAIN").await;
    s.send(":srv CAP * LS :message-tags draft/message-redaction something-else").await;
    let req = s.expect("CAP REQ").await;
    assert_eq!(req, "CAP REQ :server-time message-tags account-tag draft/message-redaction");
    s.send(":srv CAP * ACK :server-time message-tags account-tag draft/message-redaction").await;
    s.expect("CAP END").await;
    s.send(":srv 001 librarian_ :Welcome").await;
    s.send(":srv 005 librarian_ BOT=B CHANTYPES=# :are supported by this server").await;
    s.send(":srv 376 librarian_ :End of MOTD").await;

    assert_eq!(s.expect("MODE").await, "MODE librarian_ +B");
    s.expect("JOIN #test").await;
    s.send(":librarian_!l@h JOIN #test").await;
    let notice = s.expect("NOTICE #test").await;
    assert!(notice.contains("I'm librarian_, a bot."), "{notice}");

    s.send("PING :token").await;
    assert_eq!(s.expect("PONG").await, "PONG token");

    s.send(
        "@time=2026-12-01T14:03:00Z;msgid=m1;account=alice \
         :alice!a@h PRIVMSG #test :pin your toolchain with rust-toolchain.toml",
    )
    .await;
    s.send("@msgid=m2 :alice!a@h PRIVMSG #test :[off] this stays between us").await;
    s.send(":bob!b@h PRIVMSG #test :librarian_: search toolchain").await;
    assert_eq!(
        s.expect("PRIVMSG #test").await,
        "PRIVMSG #test :bob: Best matches in #test for \"toolchain\":"
    );
    assert_eq!(
        s.expect("PRIVMSG #test").await,
        "PRIVMSG #test :  [2026-12-01 14:03] <alice> pin your toolchain with rust-toolchain.toml"
    );

    s.send(":alice!a@h REDACT #test m1 :changed my mind").await;
    s.send(":bob!b@h PRIVMSG #test :librarian_: search toolchain").await;
    let gone = s.expect("PRIVMSG #test").await;
    assert!(gone.contains("No stored messages"), "{gone}");
}

#[tokio::test]
async fn bot_session_against_scripted_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { script(listener.accept().await.unwrap().0).await });

    let cfg = Config {
        host: "127.0.0.1".into(),
        port,
        tls: false,
        nick: "librarian".into(),
        username: "librarian".into(),
        realname: "test".into(),
        sasl: None,
        idle: Duration::from_secs(30),
    };
    let policy = ChannelPolicy { index: true, retention_days: None, index_bots: false };
    let librarian =
        Librarian::new(Store::open_in_memory().unwrap(), "testnet", [("#test".to_string(), policy)]);

    let mut conn = Connection::connect(&cfg).await.unwrap();
    assert_eq!(conn.nick(), "librarian_");
    assert!(conn.has_cap("draft/message-redaction"));

    // The session ends when the scripted server hangs up.
    let end = tokio::time::timeout(Duration::from_secs(20), oc::session(&mut conn, &librarian))
        .await
        .expect("session should end when the server closes");
    let err = end.unwrap_err();
    assert!(matches!(err.downcast_ref(), Some(oc_irc::Error::Closed)), "{err:#}");
    server.await.unwrap();
}

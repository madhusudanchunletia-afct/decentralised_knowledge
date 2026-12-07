//! Drives the Google client over real HTTP against a local stand-in, to
//! check the requests it actually sends: token exchange, paging, filters,
//! message creation, card updates and Pub/Sub delivery.
//!
//! The stand-in follows Google's documented shapes. It cannot prove Google
//! accepts these requests, only that they are the ones intended.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use galadriel::app::{Chat, Event, Outgoing};
use galadriel::google::{to_event, Google, ServiceAccount};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    auth: String,
    body: String,
}

fn respond(seen: &Seen) -> (u16, Value) {
    let path = seen.target.split('?').next().unwrap_or("");
    match (seen.method.as_str(), path) {
        ("POST", "/token") => {
            let assertion = seen.body.split('&').find_map(|kv| kv.strip_prefix("assertion=")).unwrap_or("");
            let claims = assertion.split('.').nth(1).unwrap_or("");
            let claims: Value = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(claims)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null);
            let scope = claims["scope"].as_str().unwrap_or("none");
            let short = scope.rsplit('/').next().unwrap_or("none");
            (200, json!({ "access_token": format!("token-for-{short}"), "expires_in": 3600 }))
        }
        ("GET", "/v1/spaces/AAA/messages") if seen.target.contains("pageToken=page2") => (
            200,
            json!({ "messages": [{
                "name": "spaces/AAA/messages/2", "sender": { "name": "users/2", "displayName": "Ben", "type": "HUMAN" },
                "createTime": "2026-03-02T10:05:00Z", "text": "21 March"
            }] }),
        ),
        ("GET", "/v1/spaces/AAA/messages") => (
            200,
            json!({ "nextPageToken": "page2", "messages": [
                { "name": "spaces/AAA/messages/1", "sender": { "name": "users/1", "displayName": "Asha", "type": "HUMAN" },
                  "createTime": "2026-03-02T10:00:00Z", "text": "when is the deadline?" },
                { "name": "spaces/AAA/messages/bot", "sender": { "name": "users/app", "type": "BOT" },
                  "createTime": "2026-03-02T10:01:00Z", "text": "a card" }
            ] }),
        ),
        ("GET", "/v1/spaces/DENIED/messages") => (
            403,
            json!({ "error": { "code": 403, "message": "Request had insufficient authentication scopes." } }),
        ),
        ("POST", "/v1/spaces/AAA/messages") => (200, json!({ "name": "spaces/AAA/messages/new1" })),
        ("PATCH", "/v1/spaces/AAA/messages/new1") => (200, json!({})),
        ("POST", "/v1/projects/p/subscriptions/s:pull") => {
            let event = json!({ "type": "ADDED_TO_SPACE", "space": { "name": "spaces/AAA", "displayName": "Census" } });
            let data = base64::engine::general_purpose::STANDARD.encode(event.to_string());
            (200, json!({ "receivedMessages": [{ "ackId": "ack-1", "message": { "data": data, "messageId": "1" } }] }))
        }
        ("POST", "/v1/projects/p/subscriptions/s:acknowledge") => (200, json!({})),
        _ => (404, json!({ "error": { "message": "no such route in the stand-in" } })),
    }
}

/// A one-thread HTTP server that answers until the listener is dropped.
fn stand_in() -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen_log = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let mut parts = line.split_whitespace();
                let (method, target) =
                    (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
                let (mut length, mut auth) = (0usize, String::new());
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    let header = header.trim_end();
                    if header.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = header.split_once(':') {
                        match k.to_ascii_lowercase().as_str() {
                            "content-length" => length = v.trim().parse().unwrap_or(0),
                            "authorization" => auth = v.trim().to_string(),
                            _ => {}
                        }
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let seen = Seen { method, target, auth, body: String::from_utf8_lossy(&body).into_owned() };
                let (status, reply) = respond(&seen);
                seen_log.lock().unwrap().push(seen);
                let reply = reply.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        }
    });
    (base, log)
}

#[test]
fn google_client_sends_the_intended_requests() {
    // A throwaway key, made here so that no key is kept in the repository.
    let Ok(key) = Command::new("openssl").args(["genrsa", "2048"]).output() else {
        eprintln!("openssl not available; skipping");
        return;
    };
    let private_key = String::from_utf8(key.stdout).unwrap();
    assert!(private_key.contains("PRIVATE KEY"), "openssl produced no key");

    // The stand-in is local: never send these requests through a proxy.
    for var in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        std::env::remove_var(var);
    }

    let (base, log) = stand_in();
    let account = ServiceAccount {
        client_email: "galadriel@project.iam.gserviceaccount.com".into(),
        private_key,
        token_uri: format!("{base}/token"),
    };
    let google = Google::with_endpoints(account, &format!("{base}/v1"), &format!("{base}/v1"));

    // Reading: pages are followed, app messages dropped, order kept.
    let messages = google.list_messages("spaces/AAA", "2026-03-01T00:00:00.000Z").unwrap();
    let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["spaces/AAA/messages/1", "spaces/AAA/messages/2"]);
    assert_eq!(messages[1].author_id.as_deref(), Some("users/2"));

    // Google's own explanation reaches the operator.
    let denied = google.list_messages("spaces/DENIED", "2026-03-01T00:00:00.000Z").unwrap_err();
    assert!(format!("{denied:#}").contains("insufficient authentication scopes"), "{denied:#}");

    // Writing and updating.
    let out = Outgoing { text: "hello".into(), thread_key: Some("galadriel-2026-03-02".into()), ..Outgoing::default() };
    let name = google.post("spaces/AAA", &out).unwrap();
    assert_eq!(name, "spaces/AAA/messages/new1");
    google.update(&name, &Outgoing { text: "changed".into(), ..Outgoing::default() }).unwrap();

    // Events.
    let received = google.pull("projects/p/subscriptions/s", 20).unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(
        to_event(&received[0].1),
        Some(Event::Added { space: "spaces/AAA".into(), space_name: "Census".into() })
    );
    google.acknowledge("projects/p/subscriptions/s", &[received[0].0.clone()]).unwrap();

    let log = log.lock().unwrap();
    let find = |method: &str, part: &str| {
        log.iter()
            .find(|s| s.method == method && s.target.contains(part))
            .unwrap_or_else(|| panic!("no {method} request containing {part}: {log:#?}"))
            .clone()
    };

    // One token per scope, reused afterwards.
    assert_eq!(log.iter().filter(|s| s.target == "/token").count(), 3, "read, send and Pub/Sub scopes");
    let token = find("POST", "/token");
    assert!(token.body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"), "{}", token.body);

    let list = find("GET", "/v1/spaces/AAA/messages?");
    assert_eq!(list.auth, "Bearer token-for-chat.app.messages.readonly");
    assert!(list.target.contains("pageSize=1000"), "{}", list.target);
    assert!(
        list.target.contains("filter=createTime+%3E+%222026-03-01T00%3A00%3A00.000Z%22")
            || list.target.contains("filter=createTime%20%3E%20%222026-03-01T00%3A00%3A00.000Z%22"),
        "{}",
        list.target
    );
    find("GET", "pageToken=page2");

    let post = find("POST", "/v1/spaces/AAA/messages");
    assert_eq!(post.auth, "Bearer token-for-chat.bot");
    assert!(post.target.contains("messageReplyOption=REPLY_MESSAGE_FALLBACK_TO_NEW_THREAD"));
    let body: Value = serde_json::from_str(&post.body).unwrap();
    assert_eq!(body["thread"]["threadKey"], "galadriel-2026-03-02");

    let patch = find("PATCH", "/v1/spaces/AAA/messages/new1");
    assert!(patch.target.contains("updateMask=text%2CcardsV2") || patch.target.contains("updateMask=text,cardsV2"));
    let body: Value = serde_json::from_str(&patch.body).unwrap();
    assert_eq!(body, json!({ "text": "changed", "cardsV2": [] }));

    let pull = find("POST", ":pull");
    assert_eq!(pull.auth, "Bearer token-for-pubsub");
    let ack = find("POST", ":acknowledge");
    assert_eq!(serde_json::from_str::<Value>(&ack.body).unwrap(), json!({ "ackIds": ["ack-1"] }));
}

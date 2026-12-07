//! Google Chat adapter: service-account tokens, the Chat REST API, Pub/Sub
//! delivery of events, and conversion to and from Galadriel's own types.
//!
//! Written from Google's published API shapes. It has not yet been run
//! against the live service; `galadriel doctor` checks each call in turn.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context as _};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::app::{normalise_ts, CardView, Chat, Event, Outgoing};
use crate::card::Person;
use crate::transcript::{Link, Msg};

const CHAT: &str = "https://chat.googleapis.com/v1";
const PUBSUB: &str = "https://pubsub.googleapis.com/v1";
/// Send and update the app's own messages.
pub const SCOPE_BOT: &str = "https://www.googleapis.com/auth/chat.bot";
/// Read every message in spaces the app belongs to. Needs one-time approval
/// by a Workspace administrator.
pub const SCOPE_READ: &str = "https://www.googleapis.com/auth/chat.app.messages.readonly";
pub const SCOPE_PUBSUB: &str = "https://www.googleapis.com/auth/pubsub";

#[derive(Debug, Clone, Deserialize)]
pub struct ServiceAccount {
    pub client_email: String,
    pub private_key: String,
    #[serde(default = "default_token_uri")]
    pub token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".into()
}

impl ServiceAccount {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading service account key {}", path.display()))?;
        serde_json::from_str(&raw)
            .with_context(|| format!("{} is not a service account key file", path.display()))
    }
}

/// HTTP plus cached access tokens for one service account.
pub struct Google {
    chat: String,
    pubsub: String,
    account: ServiceAccount,
    agent: ureq::Agent,
    tokens: RefCell<HashMap<String, (String, Instant)>>,
}

impl Google {
    pub fn new(account: ServiceAccount) -> Self {
        Self::with_endpoints(account, CHAT, PUBSUB)
    }

    /// As `new`, but talking to other base URLs. Used to test against a
    /// local stand-in for Google.
    pub fn with_endpoints(account: ServiceAccount, chat: &str, pubsub: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            // Report Google's own error text instead of a bare status code.
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        Google {
            chat: chat.to_string(),
            pubsub: pubsub.to_string(),
            account,
            agent,
            tokens: RefCell::new(HashMap::new()),
        }
    }

    /// An access token for one scope, fetched with a signed assertion.
    pub fn token(&self, scope: &str) -> anyhow::Result<String> {
        if let Some((token, expires)) = self.tokens.borrow().get(scope) {
            if *expires > Instant::now() {
                return Ok(token.clone());
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let claims = json!({
            "iss": self.account.client_email,
            "scope": scope,
            "aud": self.account.token_uri,
            "iat": now,
            "exp": now + 3600,
        });
        let key = jsonwebtoken::EncodingKey::from_rsa_pem(self.account.private_key.as_bytes())
            .context("the service account's private key is not valid")?;
        let assertion = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
            &claims,
            &key,
        )?;
        let response = self
            .agent
            .post(&self.account.token_uri)
            .send_form([
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .map_err(|e| anyhow!("requesting a token: {e}"))?;
        let body = read(response, "requesting a token")?;
        let token = body["access_token"]
            .as_str()
            .ok_or_else(|| anyhow!("the token reply had no access_token"))?
            .to_string();
        let lifetime = body["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
        self.tokens
            .borrow_mut()
            .insert(scope.to_string(), (token.clone(), Instant::now() + Duration::from_secs(lifetime)));
        Ok(token)
    }

    fn get(&self, scope: &str, url: &str, query: &[(&str, &str)]) -> anyhow::Result<Value> {
        let mut req = self.agent.get(url).header("Authorization", &format!("Bearer {}", self.token(scope)?));
        for (k, v) in query {
            req = req.query(k, v);
        }
        read(req.call().map_err(|e| anyhow!("GET {url}: {e}"))?, url)
    }

    fn send(&self, method: &str, scope: &str, url: &str, query: &[(&str, &str)], body: &Value) -> anyhow::Result<Value> {
        let auth = format!("Bearer {}", self.token(scope)?);
        let mut req = match method {
            "PATCH" => self.agent.patch(url),
            _ => self.agent.post(url),
        }
        .header("Authorization", &auth);
        for (k, v) in query {
            req = req.query(k, v);
        }
        read(req.send_json(body).map_err(|e| anyhow!("{method} {url}: {e}"))?, url)
    }

    /// Wait for events on a Pub/Sub subscription. Returns (ack id, payload).
    pub fn pull(&self, subscription: &str, max: u32) -> anyhow::Result<Vec<(String, Value)>> {
        let url = format!("{}/{subscription}:pull", self.pubsub);
        let reply = self.send("POST", SCOPE_PUBSUB, &url, &[], &json!({ "maxMessages": max }))?;
        let mut out = Vec::new();
        for received in reply["receivedMessages"].as_array().into_iter().flatten() {
            let Some(ack) = received["ackId"].as_str() else { continue };
            let data = received["message"]["data"].as_str().unwrap_or("");
            let payload = base64::engine::general_purpose::STANDARD
                .decode(data)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or(Value::Null);
            out.push((ack.to_string(), payload));
        }
        Ok(out)
    }

    /// How many events are waiting, without waiting for more. Nothing is
    /// acknowledged, so they are delivered again to the running app.
    pub fn pull_nowait(&self, subscription: &str) -> anyhow::Result<usize> {
        let url = format!("{}/{subscription}:pull", self.pubsub);
        let body = json!({ "maxMessages": 10, "returnImmediately": true });
        let reply = self.send("POST", SCOPE_PUBSUB, &url, &[], &body)?;
        Ok(reply["receivedMessages"].as_array().map_or(0, Vec::len))
    }

    pub fn acknowledge(&self, subscription: &str, ack_ids: &[String]) -> anyhow::Result<()> {
        if ack_ids.is_empty() {
            return Ok(());
        }
        let url = format!("{}/{subscription}:acknowledge", self.pubsub);
        self.send("POST", SCOPE_PUBSUB, &url, &[], &json!({ "ackIds": ack_ids }))?;
        Ok(())
    }
}

fn read(mut response: ureq::http::Response<ureq::Body>, what: &str) -> anyhow::Result<Value> {
    let status = response.status();
    let text = response.body_mut().read_to_string().unwrap_or_default();
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v["error"]["message"].as_str().or(v["error_description"].as_str()).map(String::from)
            })
            .unwrap_or(text);
        bail!("{what}: {status}: {detail}");
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).with_context(|| format!("{what}: reply was not JSON"))
}

impl Chat for Google {
    fn list_messages(&self, space: &str, since: &str) -> anyhow::Result<Vec<Msg>> {
        let url = format!("{}/{space}/messages", self.chat);
        let filter = format!("createTime > \"{since}\"");
        let mut out = Vec::new();
        let mut page = String::new();
        loop {
            let mut query = vec![("pageSize", "1000"), ("orderBy", "createTime ASC"), ("filter", filter.as_str())];
            if !page.is_empty() {
                query.push(("pageToken", page.as_str()));
            }
            let reply = self.get(SCOPE_READ, &url, &query)?;
            out.extend(reply["messages"].as_array().into_iter().flatten().filter_map(to_msg));
            match reply["nextPageToken"].as_str() {
                Some(next) if !next.is_empty() => page = next.to_string(),
                _ => break,
            }
        }
        out.sort_by(|a, b| a.ts.cmp(&b.ts));
        Ok(out)
    }

    fn post(&self, space: &str, out: &Outgoing) -> anyhow::Result<String> {
        let url = format!("{}/{space}/messages", self.chat);
        let query: &[(&str, &str)] = if out.thread_key.is_some() {
            &[("messageReplyOption", "REPLY_MESSAGE_FALLBACK_TO_NEW_THREAD")]
        } else {
            &[]
        };
        let reply = self.send("POST", SCOPE_BOT, &url, query, &to_message(out))?;
        reply["name"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow!("Chat did not return the new message's name"))
    }

    fn update(&self, message: &str, out: &Outgoing) -> anyhow::Result<()> {
        let url = format!("{}/{message}", self.chat);
        let body = json!({ "text": out.text, "cardsV2": cards(out) });
        self.send("PATCH", SCOPE_BOT, &url, &[("updateMask", "text,cardsV2")], &body)?;
        Ok(())
    }
}

fn cards(out: &Outgoing) -> Value {
    match &out.card {
        Some(c) => json!([{ "cardId": format!("card-{}", c.card_id), "card": to_card(c) }]),
        None => json!([]),
    }
}

/// The JSON body for a new Chat message.
pub fn to_message(out: &Outgoing) -> Value {
    let mut body = json!({ "text": out.text });
    if out.card.is_some() {
        body["cardsV2"] = cards(out);
    }
    if let Some(key) = &out.thread_key {
        body["thread"] = json!({ "threadKey": key });
    }
    if let Some(person) = &out.private_to {
        body["privateMessageViewer"] = json!({ "name": person });
    }
    body
}

fn to_card(c: &CardView) -> Value {
    let mut widgets: Vec<Value> =
        c.paragraphs.iter().map(|p| json!({ "textParagraph": { "text": escape(p) } })).collect();
    let mut buttons: Vec<Value> = Vec::new();
    if let Some(url) = &c.link {
        buttons.push(json!({ "text": "Open file", "onClick": { "openLink": { "url": url } } }));
    }
    for (label, function) in &c.buttons {
        buttons.push(json!({
            "text": label,
            "onClick": { "action": {
                "function": function,
                "parameters": [{ "key": "card", "value": c.card_id.to_string() }]
            } }
        }));
    }
    if !buttons.is_empty() {
        widgets.push(json!({ "buttonList": { "buttons": buttons } }));
    }
    json!({
        "header": { "title": c.title, "subtitle": c.subtitle },
        "sections": [{ "widgets": widgets }]
    })
}

/// Card text accepts a little HTML, so text taken from the chat is escaped.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn person(user: &Value) -> Option<Person> {
    let id = user["name"].as_str()?.to_string();
    let name = match user["displayName"].as_str() {
        Some(n) if !n.is_empty() => n.to_string(),
        // Some calls return only the id. Keep something readable.
        _ => {
            let tail = id.rsplit('/').next().unwrap_or(&id);
            let start = tail.len().saturating_sub(4);
            format!("user-{}", tail.get(start..).unwrap_or(tail))
        }
    };
    Some(Person { id, name })
}

/// Convert one Chat message. Returns None for messages Galadriel must not
/// treat as conversation: its own, other apps', deleted ones, and commands
/// addressed to an app.
pub fn to_msg(m: &Value) -> Option<Msg> {
    if m["sender"]["type"].as_str() == Some("BOT") || !m["deleteTime"].is_null() {
        return None;
    }
    let annotations: Vec<&Value> = m["annotations"].as_array().into_iter().flatten().collect();
    let addressed_to_app = annotations.iter().any(|a| {
        a["type"].as_str() == Some("USER_MENTION")
            && a["userMention"]["user"]["type"].as_str() == Some("BOT")
    });
    if addressed_to_app {
        return None;
    }
    let author = person(&m["sender"])?;
    let text = m["text"].as_str().unwrap_or("").to_string();

    let mut links: Vec<Link> = Vec::new();
    let mut add = |url: Option<&str>, title: &str| {
        if let Some(url) = url.filter(|u| !u.is_empty()) {
            if !links.iter().any(|l| l.url == url) {
                links.push(Link { url: url.to_string(), title: title.to_string() });
            }
        }
    };
    for a in m["attachment"].as_array().into_iter().flatten() {
        let title = a["contentName"].as_str().unwrap_or("attachment");
        match a["driveDataRef"]["driveFileId"].as_str() {
            Some(id) => add(Some(&format!("https://drive.google.com/open?id={id}")), title),
            None => add(a["downloadUri"].as_str(), title),
        }
    }
    for a in &annotations {
        if a["type"].as_str() == Some("RICH_LINK") {
            add(a["richLinkMetadata"]["uri"].as_str(), "");
        }
    }
    add(m["matchedUrl"]["url"].as_str(), "");

    if text.trim().is_empty() && links.is_empty() {
        return None;
    }
    Some(Msg {
        id: m["name"].as_str()?.to_string(),
        ts: normalise_ts(m["createTime"].as_str()?)?,
        author: author.name,
        author_id: Some(author.id),
        thread: m["thread"]["name"].as_str().and_then(|t| t.rsplit('/').next()).map(String::from),
        text,
        links,
    })
}

/// Convert one interaction event delivered by Google Chat.
pub fn to_event(e: &Value) -> Option<Event> {
    let space = e["space"]["name"].as_str()?.to_string();
    match e["type"].as_str()? {
        "ADDED_TO_SPACE" => Some(Event::Added {
            space,
            space_name: e["space"]["displayName"].as_str().unwrap_or("").to_string(),
        }),
        "REMOVED_FROM_SPACE" => Some(Event::Removed { space }),
        "MESSAGE" => {
            let m = &e["message"];
            let text = m["argumentText"].as_str().or(m["text"].as_str()).unwrap_or("");
            Some(Event::Mention { space, user: person(&e["user"])?, text: text.trim().to_string() })
        }
        "CARD_CLICKED" => {
            let function = e["action"]["actionMethodName"]
                .as_str()
                .or(e["common"]["invokedFunction"].as_str())?
                .to_string();
            let from_list = e["action"]["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["key"].as_str() == Some("card"))
                .and_then(|p| p["value"].as_str());
            let card_id =
                from_list.or(e["common"]["parameters"]["card"].as_str())?.parse().ok()?;
            Some(Event::Click { space, user: person(&e["user"])?, function, card_id })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_messages() {
        let m = json!({
            "name": "spaces/AAA/messages/abc.abc",
            "sender": { "name": "users/1234567", "displayName": "Asha Rao", "type": "HUMAN" },
            "createTime": "2026-03-02T10:00:00.123456Z",
            "text": "latest tracker https://docs.google.com/spreadsheets/d/XYZ",
            "thread": { "name": "spaces/AAA/threads/t9" },
            "attachment": [
                { "contentName": "Tracker v3.xlsx", "driveDataRef": { "driveFileId": "FILE1" } },
                { "contentName": "photo.png", "downloadUri": "https://chat.google.com/api/get_attachment_url?x=1" }
            ],
            "annotations": [
                { "type": "RICH_LINK", "richLinkMetadata": { "uri": "https://docs.google.com/spreadsheets/d/XYZ" } }
            ],
            "matchedUrl": { "url": "https://docs.google.com/spreadsheets/d/XYZ" }
        });
        let msg = to_msg(&m).unwrap();
        assert_eq!(msg.id, "spaces/AAA/messages/abc.abc");
        assert_eq!(msg.ts, "2026-03-02T10:00:00.123Z");
        assert_eq!((msg.author.as_str(), msg.author_id.as_deref()), ("Asha Rao", Some("users/1234567")));
        assert_eq!(msg.thread.as_deref(), Some("t9"));
        let urls: Vec<&str> = msg.links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://drive.google.com/open?id=FILE1",
                "https://chat.google.com/api/get_attachment_url?x=1",
                "https://docs.google.com/spreadsheets/d/XYZ"
            ]
        );
        assert_eq!(msg.links[0].title, "Tracker v3.xlsx");
    }

    #[test]
    fn skips_what_is_not_conversation() {
        let base = |extra: Value| {
            let mut m = json!({
                "name": "spaces/A/messages/1",
                "sender": { "name": "users/1", "type": "HUMAN" },
                "createTime": "2026-03-02T10:00:00Z",
                "text": "hello"
            });
            for (k, v) in extra.as_object().unwrap() {
                m[k] = v.clone();
            }
            m
        };
        let plain = to_msg(&base(json!({}))).unwrap();
        assert_eq!(plain.author, "user-1", "falls back to a readable id when no name is given");
        assert!(to_msg(&base(json!({ "sender": { "name": "users/9", "type": "BOT" } }))).is_none());
        assert!(to_msg(&base(json!({ "deleteTime": "2026-03-02T11:00:00Z" }))).is_none());
        assert!(to_msg(&base(json!({ "text": "  " }))).is_none());
        let command = base(json!({ "annotations": [
            { "type": "USER_MENTION", "userMention": { "user": { "name": "users/app", "type": "BOT" } } }
        ] }));
        assert!(to_msg(&command).is_none());
        let human_mention = base(json!({ "annotations": [
            { "type": "USER_MENTION", "userMention": { "user": { "name": "users/2", "type": "HUMAN" } } }
        ] }));
        assert!(to_msg(&human_mention).is_some());
    }

    #[test]
    fn converts_events() {
        let user = json!({ "name": "users/7", "displayName": "Ben" });
        let ben = Person { id: "users/7".into(), name: "Ben".into() };
        let space = json!({ "name": "spaces/AAA", "displayName": "Census Operation" });

        let added = json!({ "type": "ADDED_TO_SPACE", "space": space, "user": user });
        assert_eq!(
            to_event(&added),
            Some(Event::Added { space: "spaces/AAA".into(), space_name: "Census Operation".into() })
        );
        let removed = json!({ "type": "REMOVED_FROM_SPACE", "space": space });
        assert_eq!(to_event(&removed), Some(Event::Removed { space: "spaces/AAA".into() }));

        let mention = json!({ "type": "MESSAGE", "space": space, "user": user,
            "message": { "text": "@Galadriel where is the tracker?", "argumentText": " where is the tracker?" } });
        assert_eq!(
            to_event(&mention),
            Some(Event::Mention { space: "spaces/AAA".into(), user: ben.clone(), text: "where is the tracker?".into() })
        );

        let click = json!({ "type": "CARD_CLICKED", "space": space, "user": user,
            "action": { "actionMethodName": "approve", "parameters": [{ "key": "card", "value": "12" }] } });
        let expected = Event::Click { space: "spaces/AAA".into(), user: ben, function: "approve".into(), card_id: 12 };
        assert_eq!(to_event(&click), Some(expected.clone()));
        let click_alt = json!({ "type": "CARD_CLICKED", "space": space, "user": user,
            "common": { "invokedFunction": "approve", "parameters": { "card": "12" } } });
        assert_eq!(to_event(&click_alt), Some(expected));

        let bad = json!({ "type": "CARD_CLICKED", "space": space, "user": user,
            "action": { "actionMethodName": "approve", "parameters": [{ "key": "card", "value": "twelve" }] } });
        assert_eq!(to_event(&bad), None);
        assert_eq!(to_event(&json!({ "type": "SOMETHING_NEW", "space": space })), None);
        assert_eq!(to_event(&Value::Null), None);
    }

    #[test]
    fn builds_messages_and_cards() {
        let out = Outgoing {
            text: "Waiting on <users/7>.".into(),
            card: Some(CardView {
                title: "When is the deadline?".into(),
                subtitle: "Draft answer card 12".into(),
                paragraphs: vec!["21 March <b>not bold</b> & more".into()],
                link: Some("https://drive.google.com/open?id=FILE1".into()),
                buttons: vec![("Approve".into(), "approve".into()), ("Reject".into(), "reject".into())],
                card_id: 12,
            }),
            thread_key: Some("galadriel-2026-03-02".into()),
            private_to: None,
        };
        let body = to_message(&out);
        assert_eq!(body["thread"]["threadKey"], "galadriel-2026-03-02");
        assert!(body.get("privateMessageViewer").is_none());
        let card = &body["cardsV2"][0];
        assert_eq!(card["cardId"], "card-12");
        assert_eq!(card["card"]["header"]["title"], "When is the deadline?");
        let widgets = card["card"]["sections"][0]["widgets"].as_array().unwrap();
        assert_eq!(widgets[0]["textParagraph"]["text"], "21 March &lt;b&gt;not bold&lt;/b&gt; &amp; more");
        let buttons = widgets[1]["buttonList"]["buttons"].as_array().unwrap();
        assert_eq!(buttons[0]["onClick"]["openLink"]["url"], "https://drive.google.com/open?id=FILE1");
        assert_eq!(buttons[1]["onClick"]["action"]["function"], "approve");
        assert_eq!(buttons[1]["onClick"]["action"]["parameters"][0], json!({ "key": "card", "value": "12" }));

        let private = to_message(&Outgoing { text: "hi".into(), private_to: Some("users/7".into()), ..Outgoing::default() });
        assert_eq!(private["privateMessageViewer"]["name"], "users/7");
        assert!(private.get("cardsV2").is_none());
    }
}

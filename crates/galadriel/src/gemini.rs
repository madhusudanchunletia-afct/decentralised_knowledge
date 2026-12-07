//! Drafting with Gemini, through its OpenAI-compatible endpoint.

use serde_json::{json, Value};

use crate::draft::{user_prompt, SYSTEM};
use crate::transcript::Transcript;

const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
/// Environment variable holding the API key.
pub const KEY_ENV: &str = "GEMINI_API_KEY";

/// Send the transcript to the named Gemini model and return its raw reply.
pub fn draft(model: &str, t: &Transcript) -> anyhow::Result<String> {
    chat(model, SYSTEM, &user_prompt(t), true)
}

/// A one-word exchange, to check the key and the model name.
pub fn ping(model: &str) -> anyhow::Result<()> {
    chat(model, "Reply with the single word ok.", "ping", false).map(|_| ())
}

fn chat(model: &str, system: &str, user: &str, json_reply: bool) -> anyhow::Result<String> {
    let key = std::env::var(KEY_ENV)
        .map_err(|_| anyhow::anyhow!("set {KEY_ENV} to a Gemini API key to draft with Gemini"))?;

    // Use the machine's own trust store, so this works behind a company proxy.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .build()
        .into();

    let mut body = json!({
        "model": model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ]
    });
    if json_reply {
        body["response_format"] = json!({ "type": "json_object" });
    }
    let mut response = agent
        .post(ENDPOINT)
        .header("Authorization", &format!("Bearer {key}"))
        .send_json(&body)
        .map_err(|e| anyhow::anyhow!("Gemini request failed: {e}"))?;
    let status = response.status();
    let text = response.body_mut().read_to_string().unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("Gemini answered {status}: {}", text.chars().take(500).collect::<String>());
    }
    let reply: Value = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("Gemini's reply was not JSON: {e}"))?;
    reply["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Gemini's reply had no text: {reply}"))
}

/// Gemini as the drafting model for the running app.
pub struct Gemini {
    pub model: String,
}

impl crate::app::Drafter for Gemini {
    fn draft(&self, t: &Transcript) -> anyhow::Result<String> {
        draft(&self.model, t)
    }
}

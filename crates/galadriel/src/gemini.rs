//! Drafting with Gemini, through its OpenAI-compatible endpoint.

use serde_json::{json, Value};

use crate::draft::{user_prompt, SYSTEM};
use crate::transcript::Transcript;

const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
/// Environment variable holding the API key.
pub const KEY_ENV: &str = "GEMINI_API_KEY";

/// Send the transcript to the named Gemini model and return its raw reply.
pub fn draft(model: &str, t: &Transcript) -> anyhow::Result<String> {
    let key = std::env::var(KEY_ENV)
        .map_err(|_| anyhow::anyhow!("set {KEY_ENV} to a Gemini API key to draft with Gemini"))?;

    // Use the machine's own trust store, so this works behind a company proxy.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .build()
        .into();

    let body = json!({
        "model": model,
        "temperature": 0,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": SYSTEM },
            { "role": "user", "content": user_prompt(t) }
        ]
    });
    let mut response = agent
        .post(ENDPOINT)
        .header("Authorization", &format!("Bearer {key}"))
        .send_json(&body)
        .map_err(|e| anyhow::anyhow!("Gemini request failed: {e}"))?;
    let reply: Value = response
        .body_mut()
        .read_json()
        .map_err(|e| anyhow::anyhow!("reading Gemini's reply: {e}"))?;
    reply["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Gemini's reply had no text: {reply}"))
}

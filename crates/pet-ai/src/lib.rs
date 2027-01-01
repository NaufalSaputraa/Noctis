use std::io::Read as _;
use std::time::Duration;

use pet_core::AiConfig;
use pet_win32::{read_secret, CRED_TARGET_AI_KEY};
use serde_json::json;

const MAX_INPUT_CHARS: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiAction {
    Summarize,
    Explain,
}

impl AiAction {
    pub fn system_prompt(self) -> &'static str {
        match self {
            Self::Summarize => {
                "You are a concise desktop companion assistant. Summarize the user text in 2-3 short bullet points in the same language as the input."
            }
            Self::Explain => {
                "You are a concise desktop companion assistant. Briefly explain or polish the user text/error in plain language (max 4 short sentences) in the same language as the input."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    Disabled,
    EmptyInput,
    MissingEndpoint,
    InsecureEndpoint,
    Http(String),
    Parse(String),
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => write!(f, "AI module is disabled (opt-in OFF)"),
            Self::EmptyInput => write!(f, "Clipboard or dropped text is empty"),
            Self::MissingEndpoint => write!(f, "AI endpoint URL is empty"),
            Self::InsecureEndpoint => write!(
                f,
                "AI endpoint must be https:// (http:// is only allowed for loopback Ollama/LM Studio)"
            ),
            Self::Http(e) => write!(f, "AI request failed: {e}"),
            Self::Parse(e) => write!(f, "AI response parse error: {e}"),
        }
    }
}

impl std::error::Error for AiError {}

/// Resolves the API key strictly from Windows Credential Manager (or `PET_AI_API_KEY`
/// env var in Portable Mode). Never reads keys from `config.toml`.
pub fn resolve_api_key() -> Option<String> {
    read_secret(CRED_TARGET_AI_KEY)
}


/// Returns `Ok(true)` for https endpoints, `Ok(false)` for loopback http
/// (local Ollama/LM Studio), and rejects everything else. Userinfo in the
/// URL is rejected so credentials cannot hide in the authority.
pub fn validate_ai_endpoint(endpoint: &str) -> Result<bool, AiError> {
    let lower = endpoint.trim().to_ascii_lowercase();
    let (is_https, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(AiError::InsecureEndpoint);
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(AiError::InsecureEndpoint);
    }
    if is_https {
        return Ok(true);
    }
    let host = if let Some(rest) = authority.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(AiError::InsecureEndpoint);
        };
        &rest[..end]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if matches!(host, "127.0.0.1" | "localhost" | "::1") {
        Ok(false)
    } else {
        Err(AiError::InsecureEndpoint)
    }
}

fn truncate_input(raw: &str) -> &str {
    if raw.len() <= MAX_INPUT_CHARS {
        return raw;
    }
    let mut end = MAX_INPUT_CHARS;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

/// Stateless 1-step BYOK / Ollama request. Fails immediately if `config.enabled` is false.
pub fn run_one_step_action(
    config: &AiConfig,
    action: AiAction,
    input: &str,
) -> Result<String, AiError> {
    if !config.enabled {
        return Err(AiError::Disabled);
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(AiError::EmptyInput);
    }
    let endpoint = config.endpoint_url.trim();
    if endpoint.is_empty() {
        return Err(AiError::MissingEndpoint);
    }
    // Validate BEFORE reading the API key: a plaintext/non-loopback endpoint
    // must never receive the Bearer/x-goog-api-key header.
    let is_https = validate_ai_endpoint(endpoint)?;

    let safe_input = truncate_input(trimmed);
    let api_key = resolve_api_key();

    let agent = ureq::AgentBuilder::new()
        .https_only(is_https)
        // Never follow redirects with a credential header attached.
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout(REQUEST_TIMEOUT)
        .build();

    let response = if config.provider.eq_ignore_ascii_case("gemini") {
        let mut req = agent
            .post(endpoint)
            .set("Content-Type", "application/json");
        if let Some(ref key) = api_key {
            req = req.set("x-goog-api-key", key);
        }
        let body = json!({
            "contents": [{
                "parts": [{
                    "text": format!("{}\n\n---\n{}", action.system_prompt(), safe_input)
                }]
            }]
        });
        req.send_json(body)
            .map_err(|e| AiError::Http(e.to_string()))?
    } else {
        // OpenAI-compatible (`/v1/chat/completions`, Ollama, LM Studio, OpenAI, Groq, etc.)
        let mut req = agent
            .post(endpoint)
            .set("Content-Type", "application/json");
        if let Some(ref key) = api_key {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
        let body = json!({
            "model": config.model,
            "messages": [
                { "role": "system", "content": action.system_prompt() },
                { "role": "user", "content": safe_input }
            ],
            "temperature": 0.3,
            "max_tokens": 256
        });
        req.send_json(body)
            .map_err(|e| AiError::Http(e.to_string()))?
    };

    let mut body = Vec::new();
    response
        .into_reader()
        .take(256 * 1024 + 1)
        .read_to_end(&mut body)
        .map_err(|e| AiError::Parse(e.to_string()))?;
    if body.len() > 256 * 1024 {
        return Err(AiError::Parse("AI response exceeds 256 KiB".to_string()));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| AiError::Parse(e.to_string()))?;

    let text = if config.provider.eq_ignore_ascii_case("gemini") {
        json["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(|s| s.trim().to_string())
    } else {
        json["choices"][0]["message"]["content"]
            .as_str()
            .map(|s| s.trim().to_string())
    };

    text.filter(|s| !s.is_empty())
        .ok_or_else(|| AiError::Parse("No assistant text in JSON response".to_string()))
}

/// Runs a stateless AI request on a short-lived background thread.
pub fn spawn_ai_action<F>(config: AiConfig, action: AiAction, input: String, on_done: F)
where
    F: FnOnce(Result<String, AiError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("pet-ai-worker".to_string())
        .spawn(move || {
            on_done(run_one_step_action(&config, action, &input));
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pet_core::AppConfig;

    #[test]
    fn disabled_ai_refuses_immediately() {
        let cfg = AiConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(
            run_one_step_action(&cfg, AiAction::Summarize, "hello world"),
            Err(AiError::Disabled)
        );
    }

    #[test]
    fn app_config_toml_omits_ai_secrets() {
        let cfg = AppConfig::default();
        let encoded = cfg.to_toml_string().expect("encode config");
        assert!(!encoded.contains("api_key"));
        assert!(!encoded.contains("secret"));
    }

    #[test]
    fn truncate_input_respects_utf8_boundaries() {
        let mut s = "a".repeat(MAX_INPUT_CHARS - 1);
        s.push('🐱');
        let cut = truncate_input(&s);
        assert_eq!(cut.len(), MAX_INPUT_CHARS - 1);
    }

    #[test]
    fn ai_endpoint_must_be_https_or_loopback_http() {
        assert_eq!(validate_ai_endpoint("https://api.example.com/v1"), Ok(true));
        assert_eq!(
            validate_ai_endpoint("http://127.0.0.1:11434/v1/chat/completions"),
            Ok(false)
        );
        assert_eq!(validate_ai_endpoint("http://[::1]:11434/v1"), Ok(false));
        assert_eq!(
            validate_ai_endpoint("  https://api.example.com/v1  "),
            Ok(true)
        );
        assert_eq!(
            validate_ai_endpoint("http://[::1/v1"),
            Err(AiError::InsecureEndpoint)
        );
        assert_eq!(validate_ai_endpoint("http://localhost:1234/v1"), Ok(false));
        assert_eq!(
            validate_ai_endpoint("http://evil.example/v1"),
            Err(AiError::InsecureEndpoint)
        );
        assert_eq!(
            validate_ai_endpoint("https://user:pass@api.example.com/v1"),
            Err(AiError::InsecureEndpoint)
        );
        assert_eq!(
            validate_ai_endpoint("file:///etc/passwd"),
            Err(AiError::InsecureEndpoint)
        );
    }
}

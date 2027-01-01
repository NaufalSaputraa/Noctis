use pet_core::{AppConfig, MonitorInfo};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PIPE_NAME: &str = r"\\.\pipe\pet_companion_v1";
pub const IPC_VERSION: u32 = 1;
pub const MAX_NDJSON_LINE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcEnvelope {
    pub v: u32,
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(default)]
    pub payload: Value,
}

impl IpcEnvelope {
    pub fn new(msg_type: impl Into<String>, payload: Value) -> Self {
        Self {
            v: IPC_VERSION,
            msg_type: msg_type.into(),
            payload,
        }
    }

    pub fn ok(msg_type: impl Into<String>, payload: Value) -> Self {
        Self::new(msg_type, payload)
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self::new("error", serde_json::json!({ "message": message.into() }))
    }

    pub fn encode_ndjson_line(&self) -> Result<String, String> {
        let mut line = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if line.len() >= MAX_NDJSON_LINE_BYTES {
            return Err("NDJSON message exceeds max line size".to_string());
        }
        line.push('\n');
        Ok(line)
    }

    pub fn decode_ndjson_line(line: &str) -> Result<Self, String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err("empty NDJSON line".to_string());
        }
        if trimmed.len() > MAX_NDJSON_LINE_BYTES {
            return Err("NDJSON line exceeds max allowed size".to_string());
        }
        let env: Self = serde_json::from_str(trimmed).map_err(|e| e.to_string())?;
        if env.v != IPC_VERSION {
            return Err(format!("unsupported IPC protocol version: {}", env.v));
        }
        Ok(env)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockCandidateInfo {
    pub hwnd: isize,
    pub process_name: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackInfo {
    pub id: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub accent_hex: String,
    pub is_builtin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonTelemetry {
    pub fps: u32,
    pub mode: String,
    pub working_set_mb: f64,
    pub active_pet_count: usize,
    #[serde(default)]
    pub pomodoro_running: bool,
    #[serde(default)]
    pub pomodoro_is_break: bool,
    #[serde(default)]
    pub pomodoro_remaining_secs: u32,
    #[serde(default)]
    pub ai_key_configured: bool,
    #[serde(default)]
    pub webhook_token_configured: bool,
    #[serde(default)]
    pub portable_mode: bool,
    #[serde(default)]
    pub installed_packs: Vec<InstalledPackInfo>,
    pub monitors: Vec<MonitorInfo>,
    pub dock_candidates: Vec<DockCandidateInfo>,
    pub config: AppConfig,
}

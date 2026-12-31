pub mod client;
pub mod protocol;
pub mod security;
pub mod server;
pub mod webhook;

pub use client::IpcClient;
pub use protocol::{
    DaemonTelemetry, DockCandidateInfo, InstalledPackInfo, IpcEnvelope, IPC_VERSION,
    MAX_NDJSON_LINE_BYTES, PIPE_NAME,
};
pub use security::{
    build_pipe_sddl, current_user_sid_string, PipeSecurityAttributes, PIPE_CLIENT_ACCESS_MASK,
    PIPE_USER_ACCESS_MASK,
};
pub use server::{NamedPipeServer, RequestHandler};
pub use webhook::{
    constant_time_eq, generate_webhook_token, validate_webhook_request, LocalWebhookServer,
    WebhookAction, WebhookCallback, MAX_WEBHOOK_BODY_BYTES,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn sddl_excludes_everyone_and_file_create_pipe_instance() {
        let sddl = build_pipe_sddl("S-1-5-21-12345-67890-11111-1001");
        assert!(sddl.contains("S-1-5-21-12345-67890-11111-1001"));
        assert!(!sddl.contains("WD"), "Everyone must never appear in DACL");
        assert!(!sddl.contains("FW"), "FILE_GENERIC_WRITE must never appear in DACL");
        assert!(!sddl.contains("GA"), "GENERIC_ALL must never appear in DACL");
        // Bit 0x0004 is FILE_CREATE_PIPE_INSTANCE / FILE_APPEND_DATA.
        assert_eq!(PIPE_USER_ACCESS_MASK & 0x0004, 0);
        assert_eq!(PIPE_CLIENT_ACCESS_MASK & 0x0004, 0);
    }

    #[test]
    fn ndjson_framing_roundtrip_and_version_guard() {
        let env = IpcEnvelope::new(
            "physics.update",
            serde_json::json!({"gravity": 980.0, "bounciness": 0.35}),
        );
        let line = env.encode_ndjson_line().expect("encode");
        assert!(line.ends_with('\n'));
        let decoded = IpcEnvelope::decode_ndjson_line(&line).expect("decode");
        assert_eq!(decoded, env);

        let bad_ver = r#"{"v":2,"type":"ping","payload":{}}"#;
        assert!(IpcEnvelope::decode_ndjson_line(bad_ver).is_err());
    }

    #[test]
    fn named_pipe_reconnect_loop_serves_sequential_clients() {
        let pipe = format!(r"\\.\pipe\pet_companion_test_{}", std::process::id());
        let handler: RequestHandler = Arc::new(|pid, env| {
            if env.msg_type == "ping" {
                IpcEnvelope::ok("pong", serde_json::json!({ "client_pid": pid }))
            } else {
                IpcEnvelope::err("unknown")
            }
        });

        let server = NamedPipeServer::start(&pipe, handler).expect("start server");

        // Client 1 connects, sends ping, then disconnects.
        {
            let mut c1 = IpcClient::connect(&pipe).expect("connect c1");
            let reply = c1
                .request(&IpcEnvelope::new("ping", serde_json::json!({})))
                .expect("ping c1");
            assert_eq!(reply.msg_type, "pong");
            assert_eq!(
                reply.payload["client_pid"].as_u64(),
                Some(u64::from(std::process::id()))
            );
        }

        // Brief yield so server finishes DisconnectNamedPipe -> ConnectNamedPipe reuse.
        std::thread::sleep(std::time::Duration::from_millis(40));

        // Client 2 reconnects against the exact same first-instance server handle.
        {
            let mut c2 = IpcClient::connect(&pipe).expect("connect c2");
            let reply = c2
                .request(&IpcEnvelope::new("ping", serde_json::json!({})))
                .expect("ping c2");
            assert_eq!(reply.msg_type, "pong");
        }

        drop(server);
    }
}

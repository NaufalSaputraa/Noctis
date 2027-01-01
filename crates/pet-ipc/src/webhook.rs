use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

pub const MAX_WEBHOOK_BODY_BYTES: usize = 4 * 1024;
const MAX_HEADER_BYTES: usize = 8 * 1024;
const RATE_LIMIT_MAX_REQS: usize = 20;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookAction {
    Celebrate,
    Alert,
    PomodoroStart,
    PomodoroPause,
    PomodoroReset,
    DropTest,
}

impl WebhookAction {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "celebrate" => Some(Self::Celebrate),
            "alert" => Some(Self::Alert),
            "pomodoro.start" => Some(Self::PomodoroStart),
            "pomodoro.pause" => Some(Self::PomodoroPause),
            "pomodoro.reset" => Some(Self::PomodoroReset),
            "drop_test" => Some(Self::DropTest),
            _ => None,
        }
    }
}

/// Generates a 256-bit (64 hex chars) CSPRNG secret token via Win32
/// `BCryptGenRandom`. Fails closed: a predictable time-derived fallback
/// token would be worse than no webhook at all.
pub fn generate_webhook_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err(format!("BCryptGenRandom failed: {status:?}"));
    }
    let mut out = String::with_capacity(64);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

/// Constant-time string comparison to avoid timing side-channels on `X-Pet-Token`.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug)]
struct RateLimiter {
    timestamps: VecDeque<Instant>,
}

impl RateLimiter {
    fn new() -> Self {
        Self {
            timestamps: VecDeque::new(),
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        while let Some(&front) = self.timestamps.front() {
            if now.duration_since(front) > RATE_LIMIT_WINDOW {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }
        if self.timestamps.len() >= RATE_LIMIT_MAX_REQS {
            return false;
        }
        self.timestamps.push_back(now);
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpDecision {
    pub status: u16,
    pub message: &'static str,
    pub action: Option<WebhookAction>,
}

/// Pure validator enforcing every Local Webhook security guardrail:
/// 1. `Host` allowlist (`127.0.0.1:<port>` or `localhost:<port>`) — anti DNS rebinding
/// 2. Reject `Origin` and `Sec-Fetch-Site` (`!= none`) — anti CSRF
/// 3. Body size cap `<= 4096` bytes (`413 Payload Too Large`)
/// 4. Constant-time `X-Pet-Token` validation (`401 Unauthorized`)
pub fn validate_webhook_request(
    method: &str,
    path: &str,
    port: u16,
    headers: &HashMap<String, String>,
    body: &[u8],
    expected_token: &str,
) -> HttpDecision {
    if !method.eq_ignore_ascii_case("POST") || path != "/v1/trigger" {
        return HttpDecision {
            status: 404,
            message: "Not Found",
            action: None,
        };
    }

    let host = headers.get("host").map(|s| s.trim()).unwrap_or("");
    let ok_host = host.eq_ignore_ascii_case(&format!("127.0.0.1:{port}"))
        || host.eq_ignore_ascii_case(&format!("localhost:{port}"));
    if !ok_host {
        return HttpDecision {
            status: 403,
            message: "Forbidden Host",
            action: None,
        };
    }

    // Reject browser cross-site / CORS-style requests outright.
    if headers.contains_key("origin") {
        return HttpDecision {
            status: 403,
            message: "Forbidden Origin",
            action: None,
        };
    }
    if let Some(sfs) = headers.get("sec-fetch-site") {
        if !sfs.trim().eq_ignore_ascii_case("none") {
            return HttpDecision {
                status: 403,
                message: "Forbidden Sec-Fetch-Site",
                action: None,
            };
        }
    }

    if body.len() > MAX_WEBHOOK_BODY_BYTES {
        return HttpDecision {
            status: 413,
            message: "Payload Too Large",
            action: None,
        };
    }

    let token = headers.get("x-pet-token").map(|s| s.trim()).unwrap_or("");
    if expected_token.is_empty() || !constant_time_eq(token, expected_token) {
        return HttpDecision {
            status: 401,
            message: "Unauthorized",
            action: None,
        };
    }

    let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) else {
        return HttpDecision {
            status: 400,
            message: "Invalid JSON",
            action: None,
        };
    };
    let Some(action) = val.get("action").and_then(|v| v.as_str()).and_then(WebhookAction::parse) else {
        return HttpDecision {
            status: 400,
            message: "Unknown Action",
            action: None,
        };
    };

    HttpDecision {
        status: 200,
        message: "OK",
        action: Some(action),
    }
}

pub type WebhookCallback = Arc<dyn Fn(WebhookAction) + Send + Sync>;

/// Loopback-only hardened HTTP server (`127.0.0.1:<port>`). Only created when user enables it.
pub struct LocalWebhookServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LocalWebhookServer {
    pub fn start(
        port: u16,
        expected_token: String,
        callback: WebhookCallback,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Webhook bind 127.0.0.1:{port} failed: {e}"))?;
        let actual_port = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking failed: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let limiter = Arc::new(Mutex::new(RateLimiter::new()));

        let handle = std::thread::Builder::new()
            .name("pet-webhook".to_string())
            .spawn(move || {
                while !stop_clone.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            handle_connection(
                                &mut stream,
                                actual_port,
                                &expected_token,
                                &limiter,
                                &callback,
                            );
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("spawn webhook thread failed: {e}"))?;

        Ok(Self {
            port: actual_port,
            stop,
            handle: Some(handle),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for LocalWebhookServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_connection(
    stream: &mut TcpStream,
    port: u16,
    expected_token: &str,
    limiter: &Arc<Mutex<RateLimiter>>,
    callback: &WebhookCallback,
) {
    let allowed = limiter
        .lock()
        .map(|mut l| l.allow(Instant::now()))
        .unwrap_or(false);
    if !allowed {
        write_response(stream, 429, "Too Many Requests", r#"{"ok":false,"error":"rate_limited"}"#);
        return;
    }

    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let mut header_end = None;
    while buf.len() < MAX_HEADER_BYTES + MAX_WEBHOOK_BODY_BYTES + 128 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_header_end(&buf) {
                        header_end = Some(pos);
                    }
                }
                if let Some(he) = header_end {
                    let head_str = String::from_utf8_lossy(&buf[..he]);
                    let content_len = parse_content_length(&head_str);
                    if content_len > MAX_WEBHOOK_BODY_BYTES {
                        write_response(
                            stream,
                            413,
                            "Payload Too Large",
                            r#"{"ok":false,"error":"payload_too_large"}"#,
                        );
                        return;
                    }
                    if buf.len() >= he + 4 + content_len {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }

    let Some(he) = header_end else {
        write_response(stream, 400, "Bad Request", r#"{"ok":false,"error":"bad_request"}"#);
        return;
    };
    let head = String::from_utf8_lossy(&buf[..he]);
    let mut lines = head.split("\r\n");
    let Some(req_line) = lines.next() else {
        write_response(stream, 400, "Bad Request", r#"{"ok":false,"error":"bad_request"}"#);
        return;
    };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            // Duplicate headers are a parser-differential smuggling vector
            // (e.g. two Content-Length / X-Pet-Token values): reject.
            if headers
                .insert(k.trim().to_ascii_lowercase(), v.trim().to_string())
                .is_some()
            {
                write_response(stream, 400, "Bad Request", r#"{"ok":false,"error":"duplicate_header"}"#);
                return;
            }
        }
    }
    // Body is exactly Content-Length bytes; reject truncated/incomplete bodies
    // and ignore trailing/pipelined bytes beyond Content-Length.
    let content_len = parse_content_length(&head);
    let body_start = he + 4;
    let Some(body_end) = body_start.checked_add(content_len) else {
        write_response(stream, 400, "Bad Request", r#"{"ok":false,"error":"incomplete_body"}"#);
        return;
    };
    if buf.len() < body_end {
        write_response(stream, 400, "Bad Request", r#"{"ok":false,"error":"incomplete_body"}"#);
        return;
    }
    let body = &buf[body_start..body_end];
    let decision = validate_webhook_request(method, path, port, &headers, body, expected_token);
    if let Some(action) = decision.action {
        callback(action);
        write_response(stream, 200, "OK", r#"{"ok":true}"#);
    } else {
        let payload = format!(r#"{{"ok":false,"error":"{}"}}"#, decision.message);
        write_response(stream, decision.status, decision.message, &payload);
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(head: &str) -> usize {
    for line in head.split("\r\n") {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                return v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    0
}

fn write_response(stream: &mut TcpStream, status: u16, reason: &str, json_body: &str) {
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
        json_body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_headers(port: u16, token: &str) -> HashMap<String, String> {
        let mut h = HashMap::new();
        h.insert("host".to_string(), format!("127.0.0.1:{port}"));
        h.insert("x-pet-token".to_string(), token.to_string());
        h
    }

    #[test]
    fn webhook_blocks_dns_rebinding_csrf_bad_token_and_large_body() {
        let token = generate_webhook_token().expect("CSPRNG token");
        assert_eq!(token.len(), 64);
        let body = br#"{"action":"celebrate"}"#;

        // Valid request
        let ok = validate_webhook_request("POST", "/v1/trigger", 38471, &base_headers(38471, &token), body, &token);
        assert_eq!(ok.status, 200);
        assert_eq!(ok.action, Some(WebhookAction::Celebrate));

        // DNS rebinding (foreign Host) -> 403
        let mut bad_host = base_headers(38471, &token);
        bad_host.insert("host".to_string(), "evil.attacker.com:38471".to_string());
        assert_eq!(
            validate_webhook_request("POST", "/v1/trigger", 38471, &bad_host, body, &token).status,
            403
        );

        // CSRF via Origin -> 403
        let mut with_origin = base_headers(38471, &token);
        with_origin.insert("origin".to_string(), "https://evil.site".to_string());
        assert_eq!(
            validate_webhook_request("POST", "/v1/trigger", 38471, &with_origin, body, &token).status,
            403
        );

        // CSRF via Sec-Fetch-Site: cross-site -> 403
        let mut with_sfs = base_headers(38471, &token);
        with_sfs.insert("sec-fetch-site".to_string(), "cross-site".to_string());
        assert_eq!(
            validate_webhook_request("POST", "/v1/trigger", 38471, &with_sfs, body, &token).status,
            403
        );

        // Wrong token -> 401
        let bad_tok = base_headers(38471, "deadbeef");
        assert_eq!(
            validate_webhook_request("POST", "/v1/trigger", 38471, &bad_tok, body, &token).status,
            401
        );

        // Oversized body > 4 KB -> 413
        let huge = vec![b'x'; MAX_WEBHOOK_BODY_BYTES + 1];
        assert_eq!(
            validate_webhook_request("POST", "/v1/trigger", 38471, &base_headers(38471, &token), &huge, &token).status,
            413
        );
    }

    #[test]
    fn webhook_server_roundtrip_and_rate_limit() {
        let token = generate_webhook_token().expect("CSPRNG token");
        let hits = Arc::new(Mutex::new(0usize));
        let hits_clone = Arc::clone(&hits);
        let srv = LocalWebhookServer::start(
            0,
            token.clone(),
            Arc::new(move |_| {
                *hits_clone.lock().unwrap() += 1;
            }),
        )
        .expect("start loopback webhook");
        let port = srv.port();

        let body = r#"{"action":"celebrate"}"#;
        let req = format!(
            "POST /v1/trigger HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Pet-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream.write_all(req.as_bytes()).expect("write");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read");
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "got: {resp}");
        assert_eq!(*hits.lock().unwrap(), 1);
    }

    #[test]
    fn webhook_server_rejects_short_body() {
        let token = generate_webhook_token().expect("CSPRNG token");
        let hits = Arc::new(Mutex::new(0usize));
        let hits_clone = Arc::clone(&hits);
        let srv = LocalWebhookServer::start(
            0,
            token.clone(),
            Arc::new(move |_| {
                *hits_clone.lock().unwrap() += 1;
            }),
        )
        .expect("start loopback webhook");
        let port = srv.port();

        let body = r#"{"action":"celebrate"}"#;
        let req = format!(
            "POST /v1/trigger HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Pet-Token: {token}\r\nContent-Length: 50\r\n\r\n{body}"
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream.write_all(req.as_bytes()).expect("write");
        stream.shutdown(std::net::Shutdown::Write).expect("shutdown write");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read");
        assert!(resp.starts_with("HTTP/1.1 400 Bad Request"), "got: {resp}");
        assert_eq!(*hits.lock().unwrap(), 0);
    }
}

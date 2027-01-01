#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use pet_ipc::{IpcClient, IpcEnvelope, PIPE_NAME};
use serde_json::Value;
use tauri::{Manager, WindowEvent};

struct PipeState {
    client: Mutex<Option<IpcClient>>,
}

fn send_raw(state: &PipeState, msg_type: &str, payload: Value) -> Result<IpcEnvelope, String> {
    let mut guard = state.client.lock().map_err(|_| "pipe mutex poisoned".to_string())?;
    if guard.is_none() {
        *guard = Some(IpcClient::connect(PIPE_NAME).map_err(|e| e.to_string())?);
    }
    let req = IpcEnvelope::new(msg_type, payload);
    let reply = match guard.as_mut() {
        Some(client) => client.request(&req),
        None => return Err("not connected".to_string()),
    };
    match reply {
        Ok(env) => Ok(env),
        Err(err) => {
            *guard = None;
            Err(err.to_string())
        }
    }
}

/// The WebView is untrusted input: only message types the settings UI
/// actually uses may cross to the daemon. Without this, any JS running in
/// the WebView could invoke the daemon's full surface (set AI key, rotate
/// webhook token, set tier2 CLI path, install packs, ...).
const ALLOWED_IPC_TYPES: &[&str] = &[
    "state.get",
    "physics.update",
    "preset.apply",
    "action.drop_test",
    "action.recall_all",
    "toggles.set",
    "registry.list",
    "registry.install",
    "zones.update",
    "dock.select",
    "pet.spawn",
    "pet.despawn",
    "pet.update",
    "pomodoro.control",
    "wellness.update",
    "converter.update",
    "ai.update",
    "ai.set_key",
    "ai.clear_key",
    "webhook.update",
    "webhook.rotate_token",
    "pocket.remove",
    "rules.update",
    // The Pocket "Preview Arc Menu" button in UtilitiesView uses this; the
    // allowlist principle is "types the settings UI actually uses".
    "demo.preview_v095",
];

fn is_allowed_ipc_type(msg_type: &str) -> bool {
    ALLOWED_IPC_TYPES.contains(&msg_type)
}

#[tauri::command]
fn send_ipc(
    state: tauri::State<'_, PipeState>,
    msg_type: String,
    payload: Value,
) -> Result<Value, String> {
    if !is_allowed_ipc_type(&msg_type) {
        return Err(format!("IPC message type not allowed: {msg_type}"));
    }
    let reply = send_raw(&state, &msg_type, payload)?;
    if reply.msg_type == "error" {
        let msg = reply
            .payload
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("daemon returned error");
        return Err(msg.to_string());
    }
    // Forward the daemon payload verbatim. Deserializing into
    // DaemonTelemetry here silently dropped reply-only fields the UI
    // depends on (registry_packs from registry.list, new_token from
    // webhook.rotate_token), leaving Load Catalog / Generate Token dead.
    Ok(reply.payload)
}

#[tauri::command]
fn import_pack_path(state: tauri::State<'_, PipeState>, path: String) -> Result<Value, String> {
    // Validate here, not only in the file-picker filter: drag-drop and
    // direct invoke bypass the picker entirely.
    let p = std::path::Path::new(&path);
    let ext_ok = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("petpack") || e.eq_ignore_ascii_case("zip"));
    if !p.is_dir() && !ext_ok {
        return Err("only .petpack, .zip, or a Shimeji folder can be imported".to_string());
    }
    let reply = send_raw(&state, "pack.import", serde_json::json!({ "path": path }))?;
    if reply.msg_type == "error" {
        let msg = reply
            .payload
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("import rejected");
        return Err(msg.to_string());
    }
    Ok(reply.payload)
}

#[tauri::command]
fn pick_pack_file() -> Option<String> {
    rfd::FileDialog::new()
        .add_filter("PetPack", &["petpack", "zip"])
        .pick_file()
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn pick_shimeji_folder() -> Option<String> {
    rfd::FileDialog::new()
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

fn main() {
    tauri::Builder::default()
        .manage(PipeState {
            client: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            send_ipc,
            import_pack_path,
            pick_pack_file,
            pick_shimeji_folder
        ])
        .setup(|app| {
            // Orphan Protection: monitor daemon pipe heartbeat every 2s.
            // If `pet-daemon` stops and the pipe vanishes, exit cleanly (0 MB leftover).
            let handle = app.handle().clone();
            thread::Builder::new()
                .name("pet-settings-orphan-watch".to_string())
                .spawn(move || {
                    let mut consecutive_failures = 0_u32;
                    loop {
                        thread::sleep(Duration::from_secs(2));
                        let ok = match handle.try_state::<PipeState>() {
                            Some(state) => send_raw(&state, "ping", serde_json::json!({})).is_ok(),
                            None => false,
                        };
                        if ok {
                            consecutive_failures = 0;
                        } else {
                            consecutive_failures += 1;
                            if consecutive_failures >= 2 {
                                handle.exit(0);
                                break;
                            }
                        }
                    }
                })
                .ok();
            Ok(())
        })
        .on_window_event(|window, event| {
            // Spawn-on-Demand, Destroy-on-Close: terminate process completely on X.
            if let WindowEvent::CloseRequested { .. } = event {
                window.app_handle().exit(0);
            }
        })
        .run(tauri::generate_context!())
        .expect("error running pet-settings");
}

#[cfg(test)]
mod tests {
    use super::is_allowed_ipc_type;

    #[test]
    fn ipc_allowlist_blocks_unknown_and_demo_types() {
        assert!(is_allowed_ipc_type("state.get"));
        assert!(is_allowed_ipc_type("ai.set_key"));
        assert!(is_allowed_ipc_type("demo.preview_v095"));
        assert!(!is_allowed_ipc_type("demo.onboarding"));
        assert!(!is_allowed_ipc_type("pack.import"));
        assert!(!is_allowed_ipc_type("ping"));
        assert!(!is_allowed_ipc_type(""));
    }
}

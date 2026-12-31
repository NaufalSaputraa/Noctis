#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use pet_ipc::{DaemonTelemetry, IpcClient, IpcEnvelope, PIPE_NAME};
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

#[tauri::command]
fn send_ipc(
    state: tauri::State<'_, PipeState>,
    msg_type: String,
    payload: Value,
) -> Result<DaemonTelemetry, String> {
    let reply = send_raw(&state, &msg_type, payload)?;
    if reply.msg_type == "error" {
        let msg = reply
            .payload
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("daemon returned error");
        return Err(msg.to_string());
    }
    serde_json::from_value(reply.payload).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_pack_path(state: tauri::State<'_, PipeState>, path: String) -> Result<Value, String> {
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

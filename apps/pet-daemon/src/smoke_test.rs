use std::io::{Cursor, Write};
use std::sync::Arc;

use pet_converter::{build_sidecar_command, is_unc_path};
use pet_core::{
    physical_canvas_size, MonitorInfo, SmokeTestReport, DEFAULT_LOGICAL_SIZE, DEFAULT_RIM_RGBA,
};
use pet_ipc::{
    generate_webhook_token, validate_webhook_request, IpcClient, IpcEnvelope, NamedPipeServer,
    RequestHandler, MAX_WEBHOOK_BODY_BYTES,
};
use pet_pack::{load_petpack_from_bytes, PackError};
use pet_physics::{PetPhysics, PhysicsConfig, WorldBounds, MAX_DT_SEC};
use pet_render::PetCanvas;
use pet_win32::{
    enable_per_monitor_v2_dpi, enumerate_monitors, gdi_object_count, user_object_count,
    window_dpi, working_set_bytes, AudioMonitor, PetWindow,
};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const WARMUP_ITERS: u32 = 10;
const MEASURED_ITERS: u32 = 100;

/// Executes the automated `--smoke-test` contract from `PROJECT_BRIEF.md` Section 8.
/// Returns exit code `0` iff `gdi_delta == 0 && !monitors.is_empty()`.
pub fn run() -> i32 {
    enable_per_monitor_v2_dpi();
    let monitors = enumerate_monitors();

    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first());
    let initial_dpi = primary.map(|m| m.dpi_x).unwrap_or(96);
    let initial_size = physical_canvas_size(DEFAULT_LOGICAL_SIZE, initial_dpi);
    let start_x = primary.map(|m| m.work_x + 40).unwrap_or(40);
    let start_y = primary.map(|m| m.work_y + 40).unwrap_or(40);

    let mut window = match PetWindow::new(initial_size, initial_size, start_x, start_y, None) {
        Ok(w) => w,
        Err(err) => {
            eprintln!("{{\"status\":\"error\",\"message\":\"{err}\"}}");
            return 1;
        }
    };

    let dpi = window_dpi(window.hwnd());
    let canvas_px = physical_canvas_size(DEFAULT_LOGICAL_SIZE, dpi);
    let Some(mut canvas) = PetCanvas::new(canvas_px, canvas_px) else {
        eprintln!("{{\"status\":\"error\",\"message\":\"failed to allocate PetCanvas\"}}");
        return 1;
    };

    // Exercise core v0.1 window toggles safely (leaving WDA_NONE active on exit).
    let _ = window.set_exclude_from_capture(true);
    let _ = window.set_exclude_from_capture(false);
    window.set_click_through(true);
    window.set_click_through(false);

    // Warmup iterations (10 frames) to stabilize OS/GDI caches.
    for i in 0..WARMUP_ITERS {
        let phase = i as f32 * 0.25;
        canvas.render_noctis(phase, DEFAULT_RIM_RGBA);
        if let Err(err) = window.present(canvas.bgra_pixels(), canvas_px, canvas_px, Some((start_x, start_y))) {
            eprintln!("{{\"status\":\"error\",\"message\":\"warmup present failed: {err}\"}}");
            return 1;
        }
    }
    // Verify move_without_redraw succeeds and physically moves the HWND via GetWindowRect.
    let target_x = start_x + 4;
    let moved_forward = window.move_without_redraw(target_x, start_y).is_ok()
        && window
            .window_rect()
            .is_some_and(|(x, y, _, _)| x == target_x && y == start_y);
    let moved_back = window.move_without_redraw(start_x, start_y).is_ok()
        && window
            .window_rect()
            .is_some_and(|(x, y, _, _)| x == start_x && y == start_y);
    let move_ok = moved_forward && moved_back;
    if !move_ok {
        eprintln!(
            "{{\"status\":\"error\",\"message\":\"move_without_redraw failed verification: forward={moved_forward}, back={moved_back}\"}}"
        );
    }

    let gdi_before = gdi_object_count();
    let user_before = user_object_count();

    // Measured iterations (100 frames) with persistent DIBSection reuse.
    for i in 0..MEASURED_ITERS {
        let phase = (WARMUP_ITERS + i) as f32 * 0.25;
        canvas.render_noctis(phase, DEFAULT_RIM_RGBA);
        if let Err(err) = window.present(canvas.bgra_pixels(), canvas_px, canvas_px, None) {
            eprintln!("{{\"status\":\"error\",\"message\":\"measured present failed: {err}\"}}");
            return 1;
        }
    }

    let gdi_after = gdi_object_count();
    let user_after = user_object_count();
    let gdi_delta = (gdi_after as i64 - gdi_before as i64) as i32;
    let user_handles_delta = (user_after as i64 - user_before as i64) as i32;
    let ws_bytes = working_set_bytes();
    let ws_mb = ((ws_bytes as f64 / (1024.0 * 1024.0)) * 100.0).round() / 100.0;

    // Verify v0.3 physics invariants: dt clamp (<= 0.05s) and negative-coord multi-monitor bounds.
    let physics_ok = verify_physics_invariants();
    if !physics_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"physics invariant check failed\"}}");
    }

    // Verify v0.5 sandbox rejects Zip-Slip and WASAPI/SMTC monitor starts/stops cleanly
    // without crashing (even on machines with no audio device).
    let sandbox_ok = verify_sandbox_rejects_zip_slip();
    if !sandbox_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"sandbox Zip-Slip check failed\"}}");
    }
    let audio_ok = {
        let monitor = AudioMonitor::start();
        let snap = monitor.snapshot();
        drop(monitor);
        (0.0..=1.0).contains(&snap.peak)
    };

    // Verify v0.7 multi-pet (2 compact HWNDs with persistent DIBs, zero extra GDI delta).
    let multi_pet_ok = verify_multi_pet_gdi_stability(initial_size, start_x, start_y);
    if !multi_pet_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"multi-pet GDI stability failed\"}}");
    }

    // Verify v0.7 hardened Named Pipe NDJSON roundtrip.
    let ipc_ok = verify_ipc_roundtrip();
    if !ipc_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"IPC roundtrip failed\"}}");
    }

    // Verify v0.9 converter security (UNC rejection + `--` separator + no shell wrapper).
    let converter_ok = verify_converter_security();
    if !converter_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"converter security check failed\"}}");
    }

    // Verify v0.9 hardened Local Webhook security (DNS rebinding, CSRF, token, 4KB cap).
    let webhook_ok = verify_webhook_security();
    if !webhook_ok {
        eprintln!("{{\"status\":\"error\",\"message\":\"webhook security check failed\"}}");
    }

    let passed = gdi_delta == 0
        && user_handles_delta == 0
        && !monitors.is_empty()
        && move_ok
        && physics_ok
        && sandbox_ok
        && audio_ok
        && multi_pet_ok
        && ipc_ok
        && converter_ok
        && webhook_ok;
    let report = SmokeTestReport {
        status: if passed { "ok" } else { "fail" }.to_string(),
        gdi_before,
        gdi_after,
        gdi_delta,
        user_handles_delta,
        working_set_bytes: ws_bytes,
        working_set_mb: ws_mb,
        dpi,
        canvas_px,
        move_ok,
        physics_ok,
        sandbox_ok,
        audio_ok,
        multi_pet_ok,
        ipc_ok,
        converter_ok,
        webhook_ok,
        monitors,
    };

    match serde_json::to_string_pretty(&report) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("{{\"status\":\"error\",\"message\":\"json serialize failed: {err}\"}}");
            return 1;
        }
    }

    if passed {
        0
    } else {
        1
    }
}

fn verify_physics_invariants() -> bool {
    let synthetic_bounds = WorldBounds::new(vec![
        MonitorInfo {
            id: "SYNTH_LEFT".to_string(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: -1920,
            work_y: 0,
            work_width: 1920,
            work_height: 1080,
            dpi_x: 96,
            dpi_y: 96,
            is_primary: false,
        },
        MonitorInfo {
            id: "SYNTH_MAIN".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1080,
            dpi_x: 120,
            dpi_y: 120,
            is_primary: true,
        },
    ]);

    let mut physics = PetPhysics::new(-500.0, 200.0, PhysicsConfig::default());
    physics.grounded = false;
    let step = physics.step(5.0, 256.0, &synthetic_bounds, None, None, false);
    let dt_clamped = step.clamped_dt <= MAX_DT_SEC && step.clamped_dt > 0.0;

    let (neg_x, _, _, _) = synthetic_bounds.clamp_position(-800.0, 400.0, 256.0, 256.0);
    let (clamped_x, _, hit_left, _) = synthetic_bounds.clamp_position(-2500.0, 400.0, 256.0, 256.0);
    let bounds_ok = (neg_x - (-800.0)).abs() < 0.01
        && (clamped_x - (-1920.0)).abs() < 0.01
        && hit_left;

    dt_clamped && bounds_ok
}

fn verify_sandbox_rejects_zip_slip() -> bool {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        if zip.start_file("../../evil.txt", opts).is_err() {
            return false;
        }
        if zip.write_all(b"boom").is_err() {
            return false;
        }
        if zip.finish().is_err() {
            return false;
        }
    }
    let bytes = cursor.into_inner();
    matches!(
        load_petpack_from_bytes(&bytes),
        Err(PackError::PathTraversal(_))
    )
}

fn verify_multi_pet_gdi_stability(size: u32, start_x: i32, start_y: i32) -> bool {
    let Ok(mut w1) = PetWindow::new(size, size, start_x, start_y, None) else {
        return false;
    };
    let Ok(mut w2) = PetWindow::new(size, size, start_x + 120, start_y, None) else {
        return false;
    };
    let (Some(mut c1), Some(mut c2)) = (PetCanvas::new(size, size), PetCanvas::new(size, size))
    else {
        return false;
    };

    for i in 0..5 {
        c1.render_noctis(i as f32 * 0.2, DEFAULT_RIM_RGBA);
        c2.render_noctis(i as f32 * 0.2 + 1.0, DEFAULT_RIM_RGBA);
        if w1.present(c1.bgra_pixels(), size, size, None).is_err()
            || w2.present(c2.bgra_pixels(), size, size, None).is_err()
        {
            return false;
        }
    }

    let gdi_before = gdi_object_count();
    for i in 0..50 {
        c1.render_noctis(i as f32 * 0.2, DEFAULT_RIM_RGBA);
        c2.render_noctis(i as f32 * 0.2 + 1.0, DEFAULT_RIM_RGBA);
        if w1.present(c1.bgra_pixels(), size, size, None).is_err()
            || w2.present(c2.bgra_pixels(), size, size, None).is_err()
        {
            return false;
        }
    }
    let gdi_after = gdi_object_count();
    gdi_after == gdi_before
}

fn verify_ipc_roundtrip() -> bool {
    let pipe = format!(r"\\.\pipe\pet_companion_smoke_{}", std::process::id());
    let handler: RequestHandler = Arc::new(|_pid, env| {
        if env.msg_type == "ping" {
            IpcEnvelope::ok("pong", serde_json::json!({"ok": true}))
        } else {
            IpcEnvelope::err("unexpected")
        }
    });
    let Ok(server) = NamedPipeServer::start(&pipe, handler) else {
        return false;
    };
    let ok = match IpcClient::connect(&pipe) {
        Ok(mut client) => client
            .request(&IpcEnvelope::new("ping", serde_json::json!({})))
            .is_ok_and(|r| r.msg_type == "pong"),
        Err(_) => false,
    };
    drop(server);
    ok
}

fn verify_converter_security() -> bool {
    let unc_blocked = is_unc_path(std::path::Path::new(r"\\evil\share\a.png"))
        && build_sidecar_command(
            std::path::Path::new(r"C:\tools\ffmpeg.exe"),
            &[],
            std::path::Path::new(r"\\evil\share\a.png"),
            std::path::Path::new(r"C:\out\a.webp"),
        )
        .is_err();
    let shell_blocked = build_sidecar_command(
        std::path::Path::new("cmd.exe"),
        &["/C"],
        std::path::Path::new(r"C:\a.png"),
        std::path::Path::new(r"C:\b.webp"),
    )
    .is_err();
    let dd_ok = build_sidecar_command(
        std::path::Path::new(r"C:\tools\filee.exe"),
        &["-q", "80"],
        std::path::Path::new(r"C:\in\-flag.png"),
        std::path::Path::new(r"C:\out\ok.webp"),
    )
    .is_ok_and(|cmd| cmd.get_args().any(|a| a == "--"));
    unc_blocked && shell_blocked && dd_ok
}

fn verify_webhook_security() -> bool {
    use std::collections::HashMap;
    let Ok(token) = generate_webhook_token() else {
        return false;
    };
    let body = br#"{"action":"celebrate"}"#;
    let mut h = HashMap::new();
    h.insert("host".to_string(), "127.0.0.1:38471".to_string());
    h.insert("x-pet-token".to_string(), token.clone());
    let ok = validate_webhook_request("POST", "/v1/trigger", 38471, &h, body, &token).status == 200;

    let mut bad_host = h.clone();
    bad_host.insert("host".to_string(), "evil.com:38471".to_string());
    let rebind_blocked = validate_webhook_request("POST", "/v1/trigger", 38471, &bad_host, body, &token).status == 403;

    let mut csrf = h.clone();
    csrf.insert("origin".to_string(), "https://evil.com".to_string());
    let csrf_blocked = validate_webhook_request("POST", "/v1/trigger", 38471, &csrf, body, &token).status == 403;

    let mut bad_tok = h.clone();
    bad_tok.insert("x-pet-token".to_string(), "wrong".to_string());
    let auth_blocked = validate_webhook_request("POST", "/v1/trigger", 38471, &bad_tok, body, &token).status == 401;

    let huge = vec![b'a'; MAX_WEBHOOK_BODY_BYTES + 1];
    let size_blocked = validate_webhook_request("POST", "/v1/trigger", 38471, &h, &huge, &token).status == 413;

    ok && rebind_blocked && csrf_blocked && auth_blocked && size_blocked
}

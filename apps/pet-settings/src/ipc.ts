import { invoke } from "@tauri-apps/api/core";
import type { DaemonTelemetry } from "./types";

export async function ipcSend(
  msgType: string,
  payload: Record<string, unknown> = {}
): Promise<DaemonTelemetry> {
  return invoke<DaemonTelemetry>("send_ipc", { msgType, payload });
}

export async function pickPackFile(): Promise<string | null> {
  return invoke<string | null>("pick_pack_file");
}

export async function pickShimejiFolder(): Promise<string | null> {
  return invoke<string | null>("pick_shimeji_folder");
}

export async function importPackPath(path: string): Promise<{ id: string; path: string }> {
  return invoke<{ id: string; path: string }>("import_pack_path", { path });
}

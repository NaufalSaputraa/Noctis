export type Personality = "shy" | "chill" | "playful";

export interface MonitorInfo {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  work_x: number;
  work_y: number;
  work_width: number;
  work_height: number;
  dpi_x: number;
  dpi_y: number;
  is_primary: boolean;
}

export interface DockCandidateInfo {
  hwnd: number;
  process_name: string;
  title: string;
}

export interface InstalledPackInfo {
  id: string;
  name: string;
  author: string;
  description: string;
  accent_hex: string;
  is_builtin: boolean;
  preview_data_url?: string;
}

export interface PetProfile {
  id: string;
  name: string;
  pack_id: string;
  accent_hex: string;
  scale: number;
  personality: Personality;
  headphones: boolean;
  glasses: boolean;
}

export interface NoFlyZone {
  id: string;
  label: string;
  monitor_index: number;
  x_norm: number;
  y_norm: number;
  w_norm: number;
  h_norm: number;
}

export interface RuleEntry {
  id: string;
  condition: string;
  action: string;
  enabled: boolean;
}

export interface MilestoneStats {
  distance_px: number;
  companion_secs: number;
}

export interface PomodoroConfig {
  focus_minutes: number;
  break_minutes: number;
}

export interface WellnessConfig {
  enabled: boolean;
  interval_minutes: number;
}

export interface ConverterConfig {
  default_format: string;
  max_width: number;
  strip_exif: boolean;
  tier2_enabled: boolean;
  tier2_cli_path: string | null;
}

export interface AiConfig {
  enabled: boolean;
  provider: string;
  endpoint_url: string;
  model: string;
  hotkey_enabled: boolean;
}

export interface PocketItem {
  id: string;
  label: string;
  path: string;
  kind: string;
}

export interface WebhookConfig {
  enabled: boolean;
  port: number;
}

export interface RegistryEntry {
  id: string;
  name: string;
  author: string;
  version: string;
  description: string;
  accent_hex: string;
  tags?: string[];
  pose_count?: number;
  size_kb?: number;
  download_url: string;
  sha256: string;
}

export interface AppConfig {
  schema_version: number;
  exclude_from_capture: boolean;
  logical_size: number;
  target_dock_process: string | null;
  muted: boolean;
  volume: number;
  active_pack_path: string | null;
  preset: string;
  gravity: number;
  bounciness: number;
  follow_virtual_desktop: boolean;
  pets: PetProfile[];
  no_fly_zones: NoFlyZone[];
  rules: RuleEntry[];
  milestones: MilestoneStats;
  pomodoro: PomodoroConfig;
  wellness: WellnessConfig;
  converter: ConverterConfig;
  ai: AiConfig;
  webhook: WebhookConfig;
  pocket: PocketItem[];
  onboarding_completed: boolean;
  run_at_startup: boolean;
  show_speech_bubbles?: boolean;
  show_music_lyrics?: boolean;
  ghost_mode?: boolean;
  follow_cursor?: boolean;
  placement_mode?: string;
  cursor_dodge?: boolean;
  registry_url: string;
}

export interface DaemonTelemetry {
  fps: number;
  mode: string;
  working_set_mb: number;
  active_pet_count: number;
  pomodoro_running?: boolean;
  pomodoro_is_break?: boolean;
  pomodoro_remaining_secs?: number;
  ai_key_configured?: boolean;
  webhook_token_configured?: boolean;
  portable_mode?: boolean;
  new_token?: string;
  installed_packs?: InstalledPackInfo[];
  registry_packs?: RegistryEntry[];
  monitors: MonitorInfo[];
  dock_candidates: DockCandidateInfo[];
  config: AppConfig;
}

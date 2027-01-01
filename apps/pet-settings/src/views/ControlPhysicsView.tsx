import { ArrowDownToLine, RotateCcw, Shield, Volume2, VolumeX, Layers, Sparkles, Moon, Zap, MessageCircle, Music, Ghost, MousePointer, LayoutGrid, Move } from "lucide-react";
import type { DaemonTelemetry } from "../types";

interface Props {
  telemetry: DaemonTelemetry;
  onAction: (msgType: string, payload?: Record<string, unknown>) => void;
}

function sliderBg(value: number, min: number, max: number): string {
  const pct = Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100));
  return `linear-gradient(to right, #6366F1 0%, #6366F1 ${pct}%, #25325C ${pct}%, #25325C 100%)`;
}

export function ControlPhysicsView({ telemetry, onAction }: Props) {
  const { config } = telemetry;
  const primaryScale = config.pets[0]?.scale ?? 1.0;

  const presets = [
    {
      id: "deep_focus",
      title: "Deep Focus",
      desc: "Tenang, muted, minim pantulan untuk coding & menulis.",
      icon: Moon,
    },
    {
      id: "chill",
      title: "Chill Companion",
      desc: "Keseimbangan ideal: responsif, halus, ramah kerja.",
      icon: Sparkles,
    },
    {
      id: "playground",
      title: "Playground",
      desc: "Gravitasi ringan, pantulan tinggi, penuh energi.",
      icon: Zap,
    },
  ];

  const kmWalked = (config.milestones.distance_px / 3780 / 1000).toFixed(2);
  const hrsTogether = (config.milestones.companion_secs / 3600).toFixed(1);

  return (
    <div className="space-y-5">
      {/* Header + live telemetry badge */}
      <div className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-ink">Control &amp; Physics</h1>
          <p className="text-xs text-muted mt-0.5">
            Single-engine live control — setiap perubahan langsung menggerakkan pet asli di desktop.
          </p>
        </div>
        <div className="flex items-center gap-2 rounded-full border border-borderline bg-surface px-3 py-1.5 text-[11px] font-medium text-ink shrink-0">
          <span className="h-2 w-2 rounded-full bg-emerald-400" />
          <span>{telemetry.fps} FPS</span>
          <span className="text-borderline">•</span>
          <span className="text-highlight">{telemetry.mode}</span>
          <span className="text-borderline">•</span>
          <span className="text-muted">{telemetry.working_set_mb.toFixed(1)} MB</span>
        </div>
      </div>

      {/* Preset Mode Cards */}
      <div className="grid grid-cols-3 gap-3">
        {presets.map((p) => {
          const active = config.preset === p.id;
          const Icon = p.icon;
          return (
            <button
              key={p.id}
              onClick={() => onAction("preset.apply", { preset: p.id })}
              className={`text-left rounded-xl border p-3.5 transition ${
                active
                  ? "border-accent bg-accent/15 shadow-[0_0_0_1px_rgba(99,102,241,0.35)]"
                  : "border-borderline bg-surface hover:border-highlight/60"
              }`}
            >
              <div className="flex items-center gap-2 mb-1.5">
                <span
                  className={`p-1.5 rounded-lg ${
                    active ? "bg-accent text-ink" : "bg-base text-highlight"
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" />
                </span>
                <span className="text-sm font-medium text-ink">{p.title}</span>
              </div>
              <p className="text-[11px] leading-relaxed text-muted">{p.desc}</p>
            </button>
          );
        })}
      </div>

      {/* Placement Zone Selector */}
      <div className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <LayoutGrid className="w-4 h-4 text-highlight" />
            <h2 className="text-sm font-medium text-ink">Placement Zone</h2>
          </div>
          <span className="text-[11px] text-muted">
            Pilih area hidup pet supaya tidak menutupi input chat/IDE
          </span>
        </div>
        <div className="grid grid-cols-3 gap-2">
          {[
            { id: "auto", label: "Auto (Smart)" },
            { id: "top_right", label: "Top Right" },
            { id: "top_left", label: "Top Left" },
            { id: "bottom_right", label: "Bottom Right" },
            { id: "bottom_floor", label: "Bottom Floor" },
            { id: "window_perch", label: "Window Perch" },
          ].map((zone) => {
            const active = (config.placement_mode ?? "auto") === zone.id;
            return (
              <button
                key={zone.id}
                onClick={() => onAction("toggles.set", { placement_mode: zone.id })}
                className={`rounded-lg border px-2.5 py-2 text-xs font-medium transition ${
                  active
                    ? "border-accent bg-accent/20 text-ink shadow-[0_0_0_1px_rgba(99,102,241,0.35)]"
                    : "border-borderline bg-base text-muted hover:text-ink hover:border-highlight/60"
                }`}
              >
                {zone.label}
              </button>
            );
          })}
        </div>
      </div>

      {/* Interactive Physics Controls */}
      <div className="rounded-xl border border-borderline bg-surface p-4 space-y-4">
        <div className="flex items-center justify-between">
          <h2 className="text-sm font-medium text-ink">Physics Parameters</h2>
          <div className="flex items-center gap-2">
            <button
              onClick={() => onAction("action.drop_test")}
              className="flex items-center gap-1.5 rounded-lg bg-accent hover:bg-highlight px-3 py-1.5 text-xs font-medium text-ink transition"
            >
              <ArrowDownToLine className="w-3.5 h-3.5" />
              Drop Test
            </button>
            <button
              onClick={() => onAction("action.recall_all")}
              className="flex items-center gap-1.5 rounded-lg border border-borderline bg-base hover:border-highlight/60 px-3 py-1.5 text-xs font-medium text-ink transition"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              Recall All
            </button>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-x-6 gap-y-4">
          <label className="space-y-1.5">
            <div className="flex justify-between text-xs">
              <span className="text-muted">Gravity</span>
              <span className="font-mono text-ink">{Math.round(config.gravity)} px/s²</span>
            </div>
            <input
              type="range"
              min={200}
              max={2200}
              step={10}
              value={config.gravity}
              style={{ background: sliderBg(config.gravity, 200, 2200) }}
              onChange={(e) => onAction("physics.update", { gravity: Number(e.target.value) })}
              className="pet-slider"
            />
          </label>

          <label className="space-y-1.5">
            <div className="flex justify-between text-xs">
              <span className="text-muted">Bounciness</span>
              <span className="font-mono text-ink">{config.bounciness.toFixed(2)}</span>
            </div>
            <input
              type="range"
              min={0}
              max={0.9}
              step={0.02}
              value={config.bounciness}
              style={{ background: sliderBg(config.bounciness, 0, 0.9) }}
              onChange={(e) => onAction("physics.update", { bounciness: Number(e.target.value) })}
              className="pet-slider"
            />
          </label>

          <label className="space-y-1.5">
            <div className="flex justify-between text-xs">
              <span className="text-muted">Scale (All Pets)</span>
              <span className="font-mono text-ink">{primaryScale.toFixed(2)}×</span>
            </div>
            <input
              type="range"
              min={0.5}
              max={2.0}
              step={0.05}
              value={primaryScale}
              style={{ background: sliderBg(primaryScale, 0.5, 2.0) }}
              onChange={(e) => onAction("physics.update", { scale: Number(e.target.value) })}
              className="pet-slider"
            />
          </label>

          <label className="space-y-1.5">
            <div className="flex justify-between text-xs">
              <span className="text-muted">Sound Volume</span>
              <span className="font-mono text-ink">{Math.round(config.volume * 100)}%</span>
            </div>
            <input
              type="range"
              min={0}
              max={1}
              step={0.05}
              value={config.volume}
              style={{ background: sliderBg(config.volume, 0, 1) }}
              onChange={(e) => onAction("physics.update", { volume: Number(e.target.value) })}
              className="pet-slider"
            />
          </label>
        </div>
      </div>

      {/* Quick Toggles */}
      <div className="grid grid-cols-2 gap-3">
        <ToggleCard
          icon={<Shield className="w-4 h-4 text-highlight" />}
          title="Hide from Screen Share"
          subtitle="Opt-in capture privacy"
          checked={config.exclude_from_capture}
          onToggle={() =>
            onAction("toggles.set", { exclude_from_capture: !config.exclude_from_capture })
          }
        />
        <ToggleCard
          icon={
            config.muted ? (
              <VolumeX className="w-4 h-4 text-muted" />
            ) : (
              <Volume2 className="w-4 h-4 text-highlight" />
            )
          }
          title="Global Mute"
          subtitle="Senyapkan micro-foley"
          checked={config.muted}
          onToggle={() => onAction("toggles.set", { muted: !config.muted })}
        />
        <ToggleCard
          icon={<Layers className="w-4 h-4 text-highlight" />}
          title="Follow Virtual Desktop"
          subtitle="Ikuti virtual desktop aktif"
          checked={config.follow_virtual_desktop}
          onToggle={() =>
            onAction("toggles.set", { follow_virtual_desktop: !config.follow_virtual_desktop })
          }
        />
        <ToggleCard
          icon={<RotateCcw className="w-4 h-4 text-highlight" />}
          title="Run at Windows Startup"
          subtitle={
            telemetry.portable_mode
              ? "Nonaktif di Portable Mode"
              : "HKCU\\...\\Run (bersih)"
          }
          checked={!telemetry.portable_mode && Boolean(config.run_at_startup)}
          onToggle={() => {
            if (!telemetry.portable_mode) {
              onAction("toggles.set", { run_at_startup: !config.run_at_startup });
            }
          }}
        />
        <ToggleCard
          icon={<MessageCircle className="w-4 h-4 text-highlight" />}
          title="Show Speech Bubbles"
          subtitle="Sapaan & status mikro (senyap di Deep Focus)"
          checked={config.show_speech_bubbles !== false}
          onToggle={() =>
            onAction("toggles.set", {
              show_speech_bubbles: !(config.show_speech_bubbles !== false),
            })
          }
        />
        <ToggleCard
          icon={<Music className="w-4 h-4 text-highlight" />}
          title="Live Music Lyrics"
          subtitle="Lirik sinkron via SMTC + LRCLIB HTTPS"
          checked={config.show_music_lyrics !== false}
          onToggle={() =>
            onAction("toggles.set", {
              show_music_lyrics: !(config.show_music_lyrics !== false),
            })
          }
        />
        <ToggleCard
          icon={<Ghost className="w-4 h-4 text-highlight" />}
          title="Ghost Mode (Click-Through)"
          subtitle="Transparan 45%, klik menembus ke IDE"
          checked={Boolean(config.ghost_mode)}
          onToggle={() => onAction("toggles.set", { ghost_mode: !config.ghost_mode })}
        />
        <ToggleCard
          icon={<MousePointer className="w-4 h-4 text-highlight" />}
          title="Follow Cursor"
          subtitle="Pet mengikuti kursor (deadzone aman 72 px)"
          checked={Boolean(config.follow_cursor)}
          onToggle={() => onAction("toggles.set", { follow_cursor: !config.follow_cursor })}
        />
        <ToggleCard
          icon={<Move className="w-4 h-4 text-highlight" />}
          title="Smart Cursor Dodge"
          subtitle="Minggir ringan saat kursor cepat mendekat"
          checked={config.cursor_dodge !== false}
          onToggle={() =>
            onAction("toggles.set", { cursor_dodge: !(config.cursor_dodge !== false) })
          }
        />
      </div>

      {/* Zero-Guilt Milestones Strip */}
      <div className="flex items-center justify-between rounded-xl border border-borderline bg-surface/60 px-4 py-3 text-xs">
        <span className="text-muted font-medium">Zero-Guilt Milestones</span>
        <div className="flex items-center gap-6 text-ink">
          <span>
            <strong className="text-highlight font-mono">{kmWalked} km</strong> walked on taskbar
          </span>
          <span>
            <strong className="text-highlight font-mono">{hrsTogether} hrs</strong> together
          </span>
          <span>
            <strong className="text-highlight font-mono">{telemetry.active_pet_count}</strong> active pet
          </span>
        </div>
      </div>
    </div>
  );
}

function ToggleCard({
  icon,
  title,
  subtitle,
  checked,
  onToggle,
}: {
  icon: React.ReactNode;
  title: string;
  subtitle: string;
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      onClick={onToggle}
      role="switch"
      aria-checked={checked}
      aria-label={title}
      className="flex items-center justify-between gap-2 rounded-xl border border-borderline bg-surface p-3 text-left hover:border-highlight/60 transition"
    >
      <div className="flex items-center gap-2.5 min-w-0">
        <div className="shrink-0">{icon}</div>
        <div className="min-w-0">
          <div className="text-xs font-medium text-ink leading-tight">{title}</div>
          <div className="text-[10px] text-muted leading-tight">{subtitle}</div>
        </div>
      </div>
      <div
        className={`relative h-5 w-9 shrink-0 rounded-full transition ${
          checked ? "bg-accent" : "bg-borderline"
        }`}
      >
        <span
          className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
            checked ? "left-4" : "left-0.5"
          }`}
        />
      </div>
    </button>
  );
}

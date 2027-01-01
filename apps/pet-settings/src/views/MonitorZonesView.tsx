import { useRef, useState } from "react";
import { Monitor, Trash2, X } from "lucide-react";
import type { DaemonTelemetry, NoFlyZone } from "../types";

interface Props {
  telemetry: DaemonTelemetry;
  onAction: (msgType: string, payload?: Record<string, unknown>) => void;
}

export function MonitorZonesView({ telemetry, onAction }: Props) {
  const { config, monitors, dock_candidates } = telemetry;
  const activeMonitor = monitors.find((m) => m.is_primary) ?? monitors[0];
  const mapRef = useRef<HTMLDivElement | null>(null);
  const [dragStart, setDragStart] = useState<{ x: number; y: number } | null>(null);
  const [dragCurr, setDragCurr] = useState<{ x: number; y: number } | null>(null);

  const toNorm = (e: React.MouseEvent<HTMLDivElement>) => {
    const rect = mapRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return {
      x: Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width)),
      y: Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height)),
    };
  };

  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).dataset.role === "delete-zone") return;
    const pt = toNorm(e);
    setDragStart(pt);
    setDragCurr(pt);
  };

  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!dragStart) return;
    setDragCurr(toNorm(e));
  };

  const handleMouseUp = () => {
    if (!dragStart || !dragCurr) return;
    const x_norm = Math.min(dragStart.x, dragCurr.x);
    const y_norm = Math.min(dragStart.y, dragCurr.y);
    const w_norm = Math.abs(dragCurr.x - dragStart.x);
    const h_norm = Math.abs(dragCurr.y - dragStart.y);
    setDragStart(null);
    setDragCurr(null);

    if (w_norm < 0.04 || h_norm < 0.06) return;
    const newZone: NoFlyZone = {
      id: `zone-${Date.now()}`,
      label: `No-Fly Zone ${config.no_fly_zones.length + 1}`,
      monitor_index: 0,
      x_norm,
      y_norm,
      w_norm,
      h_norm,
    };
    onAction("zones.update", { no_fly_zones: [...config.no_fly_zones, newZone] });
  };

  const removeZone = (id: string) => {
    onAction("zones.update", {
      no_fly_zones: config.no_fly_zones.filter((z) => z.id !== id),
    });
  };

  const clearZones = () => {
    onAction("zones.update", { no_fly_zones: [] });
  };

  const previewRect =
    dragStart && dragCurr
      ? {
          left: `${Math.min(dragStart.x, dragCurr.x) * 100}%`,
          top: `${Math.min(dragStart.y, dragCurr.y) * 100}%`,
          width: `${Math.abs(dragCurr.x - dragStart.x) * 100}%`,
          height: `${Math.abs(dragCurr.y - dragStart.y) * 100}%`,
        }
      : null;

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-ink">Monitor Zones</h1>
          <p className="text-xs text-muted mt-0.5">
            Klik dan drag pada miniatur monitor untuk menandai area larangan (No-Fly Zones).
          </p>
        </div>
        <button
          onClick={clearZones}
          disabled={config.no_fly_zones.length === 0}
          className="flex items-center gap-1.5 rounded-lg border border-borderline bg-surface px-3 py-1.5 text-xs text-muted hover:text-ink hover:border-highlight/60 disabled:opacity-40 transition"
        >
          <Trash2 className="w-3.5 h-3.5" />
          Clear All
        </button>
      </div>

      {/* Interactive Miniature Monitor Map */}
      <div className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between text-xs">
          <div className="flex items-center gap-2 text-ink font-medium">
            <Monitor className="w-4 h-4 text-highlight" />
            <span>
              {activeMonitor?.id ?? "Primary Display"} ({activeMonitor?.width ?? 1920}×
              {activeMonitor?.height ?? 1080} • {Math.round(((activeMonitor?.dpi_x ?? 96) / 96) * 100)}% DPI)
            </span>
          </div>
          <span className="text-muted">{config.no_fly_zones.length} No-Fly Zone(s)</span>
        </div>

        <div
          ref={mapRef}
          onMouseDown={handleMouseDown}
          onMouseMove={handleMouseMove}
          onMouseUp={handleMouseUp}
          onMouseLeave={handleMouseUp}
          className="relative aspect-[16/9] w-full max-w-[600px] mx-auto rounded-lg border border-borderline bg-base overflow-hidden cursor-crosshair"
        >
          {/* Subtle grid */}
          <div
            className="absolute inset-0 opacity-20 pointer-events-none"
            style={{
              backgroundImage:
                "linear-gradient(to right, #25325C 1px, transparent 1px), linear-gradient(to bottom, #25325C 1px, transparent 1px)",
              backgroundSize: "10% 10%",
            }}
          />

          {/* Existing No-Fly Zones (semi-transparent + dashed #818CF8 + hover ×) */}
          {config.no_fly_zones.map((z) => (
            <div
              key={z.id}
              style={{
                left: `${z.x_norm * 100}%`,
                top: `${z.y_norm * 100}%`,
                width: `${z.w_norm * 100}%`,
                height: `${z.h_norm * 100}%`,
                backgroundColor: "rgba(99, 102, 241, 0.22)",
                borderColor: "#818CF8",
              }}
              className="group absolute border-2 border-dashed rounded flex items-center justify-center"
            >
              <span className="text-[10px] font-medium text-ink px-1.5 py-0.5 rounded bg-base/75 truncate max-w-[90%]">
                {z.label}
              </span>
              <button
                data-role="delete-zone"
                onClick={() => removeZone(z.id)}
                title="Hapus zona"
                aria-label={`Hapus zona ${z.label}`}
                className="opacity-0 group-hover:opacity-100 focus:opacity-100 absolute top-1 right-1 h-5 w-5 rounded-full bg-base/90 border border-highlight/70 text-ink flex items-center justify-center hover:bg-accent transition"
              >
                <X className="w-3 h-3 pointer-events-none" />
              </button>
            </div>
          ))}

          {/* Active Drag Selection */}
          {previewRect && (
            <div
              style={{
                ...previewRect,
                backgroundColor: "rgba(99, 102, 241, 0.22)",
                borderColor: "#818CF8",
              }}
              className="absolute border-2 border-dashed rounded pointer-events-none"
            />
          )}

          {/* Highlighted Dock / Taskbar edge indicator */}
          <div className="absolute bottom-0 left-0 right-0 h-3 bg-accent/35 border-t border-highlight flex items-center justify-center pointer-events-none">
            <span className="text-[9px] uppercase tracking-wider text-ink/80">
              {config.target_dock_process ? `Dock: ${config.target_dock_process}` : "Taskbar / Dock Edge"}
            </span>
          </div>
        </div>
      </div>

      {/* Live Target Dock Picker */}
      <div className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div>
          <h2 className="text-sm font-medium text-ink">Target Dock Picker</h2>
          <p className="text-[11px] text-muted">
            Pilih jendela floating dock pihak ketiga sebagai lantai utama pet, atau gunakan Taskbar Windows.
          </p>
        </div>

        <div className="grid grid-cols-2 gap-2.5">
          <button
            onClick={() => onAction("dock.select", { process_name: "", hwnd: 0 })}
            className={`rounded-lg border px-3 py-2 text-left text-xs transition ${
              !config.target_dock_process
                ? "border-accent bg-accent/15 text-ink"
                : "border-borderline bg-base text-muted hover:text-ink"
            }`}
          >
            <div className="font-medium">Auto (Windows Taskbar)</div>
            <div className="text-[10px] opacity-80">Shell_TrayWnd + ABM_GETSTATE</div>
          </button>

          {dock_candidates.map((cand) => {
            const active = config.target_dock_process?.toLowerCase() === cand.process_name.toLowerCase();
            return (
              <button
                key={`${cand.hwnd}-${cand.process_name}`}
                onClick={() =>
                  onAction("dock.select", {
                    process_name: cand.process_name,
                    hwnd: cand.hwnd,
                  })
                }
                className={`rounded-lg border px-3 py-2 text-left text-xs transition min-w-0 ${
                  active
                    ? "border-accent bg-accent/15 text-ink"
                    : "border-borderline bg-base text-muted hover:text-ink"
                }`}
              >
                <div className="font-medium truncate">{cand.process_name}</div>
                <div className="text-[10px] opacity-80 truncate">{cand.title || "Floating bar"}</div>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}

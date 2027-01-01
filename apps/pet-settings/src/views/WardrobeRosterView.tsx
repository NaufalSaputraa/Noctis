import { useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Plus, Trash2, Upload, FolderOpen, Search } from "lucide-react";
import type { DaemonTelemetry, Personality } from "../types";
import { importPackPath, pickPackFile, pickShimejiFolder } from "../ipc";

interface Props {
  telemetry: DaemonTelemetry;
  onAction: (msgType: string, payload?: Record<string, unknown>) => void;
}

const PERSONALITIES: { id: Personality; label: string }[] = [
  { id: "shy", label: "Shy" },
  { id: "chill", label: "Chill" },
  { id: "playful", label: "Playful" },
];

const REGISTRY_TAGS = ["All", "Cute", "Elegant", "Shimeji", "Pixel"] as const;

export function WardrobeRosterView({ telemetry, onAction }: Props) {
  const { config } = telemetry;
  const [importStatus, setImportStatus] = useState<string | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [activeTag, setActiveTag] = useState<string>("All");

  const filteredRegistry = (telemetry.registry_packs ?? []).filter((pack) => {
    const matchesTag =
      activeTag === "All" ||
      (pack.tags ?? []).some((t) => t.toLowerCase() === activeTag.toLowerCase());
    const q = searchQuery.trim().toLowerCase();
    const matchesQuery =
      !q ||
      pack.name.toLowerCase().includes(q) ||
      pack.author.toLowerCase().includes(q) ||
      pack.description.toLowerCase().includes(q) ||
      (pack.tags ?? []).some((t) => t.toLowerCase().includes(q));
    return matchesTag && matchesQuery;
  });

  const handleImportPath = async (path: string) => {
    try {
      setImportStatus("Memvalidasi sandbox...");
      const res = await importPackPath(path);
      setImportStatus(`Berhasil diimpor: ${res.id}`);
      onAction("state.get");
    } catch (err) {
      setImportStatus(`Ditolak / fallback: ${String(err)}`);
    }
  };

  const browsePack = async () => {
    const selected = await pickPackFile();
    if (selected) await handleImportPath(selected);
  };

  const browseShimeji = async () => {
    const selected = await pickShimejiFolder();
    if (selected) await handleImportPath(selected);
  };

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!active) return;
        const p = event.payload;
        if (p.type === "enter" || p.type === "over") {
          setDragOver(true);
        } else if (p.type === "leave") {
          setDragOver(false);
        } else if (p.type === "drop") {
          setDragOver(false);
          const droppedPath = p.paths?.[0];
          if (droppedPath) {
            void handleImportPath(droppedPath);
          }
        }
      })
      .then((fn) => {
        if (active) unlisten = fn;
        else fn();
      })
      .catch(() => {
        // Ignore outside Tauri WebView environments.
      });
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-ink">Wardrobe &amp; Multi-Pet Roster</h1>
          <p className="text-xs text-muted mt-0.5">
            Atur pet aktif di desktop (+1–3 MB RAM per pet tambahan) &amp; impor paket karakter aman.
          </p>
        </div>
        <button
          onClick={() => onAction("pet.spawn", {})}
          disabled={config.pets.length >= 8}
          className="flex items-center gap-1.5 rounded-lg bg-accent hover:bg-highlight px-3 py-1.5 text-xs font-medium text-ink disabled:opacity-40 transition shrink-0"
        >
          <Plus className="w-3.5 h-3.5" />
          Spawn Pet
        </button>
      </div>

      {/* Active Pets Roster */}
      <div className="grid grid-cols-1 gap-3">
        {config.pets.map((pet) => (
          <div
            key={pet.id}
            className="rounded-xl border border-borderline bg-surface p-3.5 flex flex-wrap items-center justify-between gap-3"
          >
            {/* Identity */}
            <div className="flex items-center gap-3 min-w-[140px]">
              <span
                className="h-9 w-9 rounded-lg border border-borderline flex items-center justify-center shrink-0"
                style={{ backgroundColor: `${pet.accent_hex}26` }}
              >
                <span className="h-3.5 w-3.5 rounded-full" style={{ backgroundColor: pet.accent_hex }} />
              </span>
              <div className="min-w-0">
                <div className="text-sm font-medium text-ink truncate">{pet.name}</div>
                <div className="text-[10px] text-muted font-mono truncate">
                  {pet.id} · {pet.pack_id}
                </div>
              </div>
            </div>

            {/* Personality pills */}
            <div className="flex items-center gap-1 rounded-lg bg-base p-1 border border-borderline">
              {PERSONALITIES.map((per) => (
                <button
                  key={per.id}
                  aria-pressed={pet.personality === per.id}
                  onClick={() => onAction("pet.update", { id: pet.id, personality: per.id })}
                  className={`px-2 py-1 rounded text-[11px] font-medium transition ${
                    pet.personality === per.id
                      ? "bg-accent text-ink"
                      : "text-muted hover:text-ink"
                  }`}
                >
                  {per.label}
                </button>
              ))}
            </div>

            {/* Scale compact control */}
            <div className="flex items-center gap-2 min-w-[110px]">
              <span className="text-[11px] text-muted font-mono">{pet.scale.toFixed(1)}×</span>
              <input
                type="range"
                aria-label={`Skala ${pet.name}`}
                min={0.5}
                max={2.0}
                step={0.1}
                value={pet.scale}
                style={{
                  background: `linear-gradient(to right, #6366F1 0%, #6366F1 ${((pet.scale - 0.5) / 1.5) * 100}%, #25325C ${((pet.scale - 0.5) / 1.5) * 100}%, #25325C 100%)`,
                }}
                onChange={(e) => onAction("pet.update", { id: pet.id, scale: Number(e.target.value) })}
                className="pet-slider w-20"
              />
            </div>

            {/* Despawn (clean UI without misaligned vector accessories) */}
            <div className="flex items-center gap-1.5 shrink-0">
              <button
                onClick={() => onAction("pet.despawn", { id: pet.id })}
                disabled={config.pets.length <= 1}
                title={config.pets.length <= 1 ? "Minimal 1 pet harus aktif" : "Remove pet"}
                className="p-1.5 rounded-lg border border-borderline bg-base text-muted hover:text-rose-400 hover:border-rose-400/50 disabled:opacity-35 transition"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        ))}
      </div>

      {/* Import Sprite Pack (drag-and-drop + click dialog for .petpack / Shimeji folder) */}
      <div
        onDragOver={(e) => {
          e.preventDefault();
          setDragOver(true);
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragOver(false);
          const f = e.dataTransfer.files?.[0] as (File & { path?: string }) | undefined;
          if (f?.path) {
            void handleImportPath(f.path);
          } else {
            setImportStatus("Gunakan tombol Browse di bawah untuk memilih file/folder.");
          }
        }}
        className={`rounded-xl border-2 border-dashed p-4 text-center transition ${
          dragOver ? "border-highlight bg-accent/15" : "border-borderline bg-surface/60"
        }`}
      >
        <p className="text-xs font-medium text-ink mb-2">
          Import Sprite Pack (.petpack / Shimeji .zip / Folder)
        </p>
        <div className="flex items-center justify-center gap-2">
          <button
            onClick={() => void browsePack()}
            className="flex items-center gap-1.5 rounded-lg border border-borderline bg-base hover:border-highlight/60 px-3 py-1.5 text-xs text-ink transition"
          >
            <Upload className="w-3.5 h-3.5 text-highlight" />
            Browse .petpack / .zip
          </button>
          <button
            onClick={() => void browseShimeji()}
            className="flex items-center gap-1.5 rounded-lg border border-borderline bg-base hover:border-highlight/60 px-3 py-1.5 text-xs text-ink transition"
          >
            <FolderOpen className="w-3.5 h-3.5 text-highlight" />
            Browse Shimeji Folder
          </button>
        </div>
        {importStatus && <p className="text-[11px] text-highlight mt-2">{importStatus}</p>}
      </div>

      {/* Character Gallery (official & imported .petpack) */}
      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <h2 className="text-xs font-medium text-muted uppercase tracking-wider">
            Character Gallery
          </h2>
          <span className="text-[10px] text-muted">
            1-klik ganti karakter atau spawn bersamaan di desktop
          </span>
        </div>
        <div className="grid grid-cols-2 sm:grid-cols-3 gap-3">
          {(telemetry.installed_packs && telemetry.installed_packs.length > 0
            ? telemetry.installed_packs
            : [
                {
                  id: "noctis",
                  name: "Noctis",
                  author: "Noctis Official",
                  description: "Chibi cyber cat — cute & playful",
                  accent_hex: "#6366F1",
                  is_builtin: true,
                },
                {
                  id: "selene",
                  name: "Selene",
                  author: "Noctis Official",
                  description: "Celestial moon maiden — graceful & serene",
                  accent_hex: "#A78BFA",
                  is_builtin: true,
                },
              ]
          ).map((card) => {
            const primary = config.pets[0];
            const isActive = config.pets.some(
              (p) =>
                p.pack_id === card.id ||
                (card.id === "noctis" && p.pack_id === "cyber-neko-indigo")
            );
            return (
              <div
                key={card.id}
                className={`rounded-xl border p-3.5 space-y-2.5 transition ${
                  isActive
                    ? "border-accent bg-accent/10"
                    : "border-borderline bg-surface hover:border-highlight/50"
                }`}
              >
                <div className="flex items-center gap-2.5">
                  {card.preview_data_url ? (
                    <img
                      src={card.preview_data_url}
                      alt={card.name}
                      className="h-14 w-14 rounded-xl bg-base/80 border border-borderline object-contain p-1 shrink-0"
                    />
                  ) : (
                    <div className="h-14 w-14 rounded-xl bg-base/80 border border-borderline flex items-center justify-center shrink-0">
                      <span
                        className="h-4 w-4 rounded-full"
                        style={{ backgroundColor: card.accent_hex }}
                      />
                    </div>
                  )}
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-semibold text-ink truncate">{card.name}</span>
                      <span className="text-[10px] text-muted shrink-0">
                        {isActive ? "Active" : card.is_builtin ? "Built-in" : "Imported"}
                      </span>
                    </div>
                    <p className="text-[11px] text-muted leading-snug line-clamp-2">
                      {card.description || `by ${card.author}`}
                    </p>
                  </div>
                </div>
                <div className="flex items-center gap-1.5 pt-0.5">
                  <button
                    onClick={() =>
                      primary &&
                      onAction("pet.update", {
                        id: primary.id,
                        pack_id: card.id,
                        name: card.name,
                        accent_hex: card.accent_hex,
                      })
                    }
                    className="flex-1 rounded-md border border-borderline bg-base hover:border-highlight/60 py-1 text-[11px] font-medium text-ink transition"
                  >
                    Apply
                  </button>
                  <button
                    onClick={() =>
                      onAction("pet.spawn", {
                        pack_id: card.id,
                        name: card.name,
                        accent_hex: card.accent_hex,
                      })
                    }
                    disabled={config.pets.length >= 8}
                    className="flex-1 rounded-md bg-accent/25 border border-accent/50 hover:bg-accent/40 py-1 text-[11px] font-medium text-ink disabled:opacity-40 transition"
                  >
                    + Spawn
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* Explore Community Packs (HTTPS-only + SHA-256 verified) */}
      <div className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-medium text-ink">Explore Community Packs</h2>
            <p className="text-[10px] text-muted">
              HTTPS-only &amp; verifikasi SHA-256 otomatis sebelum masuk 6-layer sandbox.
            </p>
          </div>
          <button
            onClick={() => void onAction("registry.list")}
            className="rounded-lg border border-borderline bg-base hover:border-highlight/60 px-3 py-1.5 text-[11px] text-ink transition"
          >
            Load Catalog
          </button>
        </div>
        {telemetry.registry_packs && telemetry.registry_packs.length > 0 && (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <div className="relative flex-1 min-w-[180px]">
                <Search className="w-3.5 h-3.5 text-muted absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder="Cari nama, author, atau tag..."
                  aria-label="Cari pack komunitas"
                  className="w-full rounded-lg border border-borderline bg-base pl-8 pr-3 py-1.5 text-[11px] text-ink placeholder:text-muted focus:outline-none focus:border-highlight/60"
                />
              </div>
              <div className="flex items-center gap-1 flex-wrap">
                {REGISTRY_TAGS.map((tag) => (
                  <button
                    key={tag}
                    onClick={() => setActiveTag(tag)}
                    className={`px-2.5 py-1 rounded-full border text-[10px] font-medium transition ${
                      activeTag === tag
                        ? "border-accent bg-accent/25 text-ink"
                        : "border-borderline bg-base text-muted hover:text-ink"
                    }`}
                  >
                    {tag}
                  </button>
                ))}
              </div>
            </div>

            {filteredRegistry.length === 0 ? (
              <p className="text-[11px] text-muted text-center py-2">
                Tidak ada pack yang cocok dengan pencarian/filter saat ini.
              </p>
            ) : (
              <div className="grid grid-cols-3 gap-2.5">
                {filteredRegistry.map((pack) => (
                  <div
                    key={pack.id}
                    className="rounded-lg border border-borderline bg-base p-3 space-y-2"
                  >
                    <div className="flex items-center justify-between">
                      <span
                        className="h-2.5 w-2.5 rounded-full"
                        style={{ backgroundColor: pack.accent_hex }}
                      />
                      <span className="text-[10px] font-mono text-muted">v{pack.version}</span>
                    </div>
                    <div>
                      <div className="text-xs font-medium text-ink">{pack.name}</div>
                      <div className="text-[10px] text-muted leading-tight mt-0.5">
                        {pack.description}
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-1 text-[9px] text-muted">
                      {pack.pose_count ? (
                        <span className="px-1.5 py-0.5 rounded bg-surface border border-borderline">
                          {pack.pose_count} pose
                        </span>
                      ) : null}
                      {pack.size_kb ? (
                        <span className="px-1.5 py-0.5 rounded bg-surface border border-borderline">
                          {pack.size_kb} KB
                        </span>
                      ) : null}
                      {(pack.tags ?? []).slice(0, 2).map((tag) => (
                        <span
                          key={tag}
                          className="px-1.5 py-0.5 rounded bg-accent/15 text-highlight"
                        >
                          {tag}
                        </span>
                      ))}
                    </div>
                    <button
                      onClick={() =>
                        void onAction("registry.install", pack as unknown as Record<string, unknown>)
                      }
                      className="w-full rounded-md bg-accent/20 border border-accent/40 hover:bg-accent/35 py-1 text-[11px] text-ink transition"
                    >
                      Install (SHA-256)
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

import { useEffect, useRef, useState } from "react";
import { Timer, FolderOutput, Sparkles, Webhook, KeyRound, Copy, Check, Play, Pause, RotateCcw } from "lucide-react";
import type { DaemonTelemetry } from "../types";

interface Props {
  telemetry: DaemonTelemetry;
  onAction: (msgType: string, payload?: Record<string, unknown>) => Promise<DaemonTelemetry | null>;
}

/**
 * Number/text fields bound straight to telemetry fight the user: clearing
 * "25" to type "45" sends 0, the daemon clamps it to 1, and the field
 * rewrites itself mid-typing (45 becomes 145 -> clamped 120). These draft
 * inputs keep local text while focused and commit once on blur/Enter.
 */
function DraftNumberInput({
  value, min, max, onCommit, className, ariaLabel,
}: {
  value: number; min: number; max: number;
  onCommit: (n: number) => void; className?: string; ariaLabel: string;
}) {
  const [draft, setDraft] = useState(String(value));
  const focused = useRef(false);
  useEffect(() => { if (!focused.current) setDraft(String(value)); }, [value]);
  const commit = () => {
    const n = Number(draft);
    if (draft.trim() !== "" && Number.isFinite(n)) {
      const clamped = Math.max(min, Math.min(max, Math.round(n)));
      setDraft(String(clamped));
      if (clamped !== value) onCommit(clamped);
    } else {
      setDraft(String(value));
    }
  };
  return (
    <input
      type="number" min={min} max={max} value={draft} aria-label={ariaLabel}
      onFocus={() => { focused.current = true; }}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => { focused.current = false; commit(); }}
      onKeyDown={(e) => { if (e.key === "Enter") (e.target as HTMLInputElement).blur(); }}
      className={className}
    />
  );
}

function DraftTextInput({
  value, onCommit, className, placeholder, ariaLabel,
}: {
  value: string; onCommit: (s: string) => void;
  className?: string; placeholder?: string; ariaLabel: string;
}) {
  const [draft, setDraft] = useState(value);
  const focused = useRef(false);
  useEffect(() => { if (!focused.current) setDraft(value); }, [value]);
  const commit = () => {
    const trimmed = draft.trim();
    setDraft(trimmed);
    if (trimmed !== value) onCommit(trimmed);
  };
  return (
    <input
      type="text" value={draft} placeholder={placeholder} aria-label={ariaLabel}
      onFocus={() => { focused.current = true; }}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => { focused.current = false; commit(); }}
      onKeyDown={(e) => { if (e.key === "Enter") (e.target as HTMLInputElement).blur(); }}
      className={className}
    />
  );
}

function formatTimer(secs: number): string {
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function UtilitiesView({ telemetry, onAction }: Props) {
  const { config } = telemetry;
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [cliPathInput, setCliPathInput] = useState(config.converter.tier2_cli_path ?? "");
  const [generatedToken, setGeneratedToken] = useState<string | null>(null);
  const [copiedToken, setCopiedToken] = useState(false);

  const remaining = telemetry.pomodoro_remaining_secs ?? config.pomodoro.focus_minutes * 60;
  const running = Boolean(telemetry.pomodoro_running);

  const handleSaveKey = async () => {
    const trimmed = apiKeyInput.trim();
    if (!trimmed) return;
    await onAction("ai.set_key", { api_key: trimmed });
    setApiKeyInput("");
  };

  const handleRotateToken = async () => {
    const res = await onAction("webhook.rotate_token");
    if (res?.new_token) {
      setGeneratedToken(res.new_token);
      setCopiedToken(false);
    }
  };

  const handleCopyToken = async () => {
    if (!generatedToken) return;
    await navigator.clipboard.writeText(generatedToken);
    setCopiedToken(true);
    window.setTimeout(() => setCopiedToken(false), 1800);
  };

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-semibold tracking-tight text-ink">Utilities &amp; Modules</h1>
        <p className="text-xs text-muted mt-0.5">
          Modul opsional v0.9 — seluruh fitur di bawah OFF secara default agar RAM tetap minimal.
        </p>
      </div>

      {/* 1. Visual Pomodoro & Wellness Nudge */}
      <section className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Timer className="w-4 h-4 text-highlight" />
            <h2 className="text-sm font-medium text-ink">Visual Pomodoro &amp; Wellness</h2>
          </div>
          <span className="font-mono text-sm text-highlight">
            {telemetry.pomodoro_is_break ? "BREAK " : "FOCUS "}
            {formatTimer(remaining)}
          </span>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <button
              onClick={() => onAction("pomodoro.control", { cmd: running ? "pause" : "start" })}
              className="flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-ink hover:opacity-90 transition"
            >
              {running ? <Pause className="w-3.5 h-3.5" /> : <Play className="w-3.5 h-3.5" />}
              <span>{running ? "Pause" : "Start"}</span>
            </button>
            <button
              onClick={() => onAction("pomodoro.control", { cmd: "reset" })}
              className="flex items-center gap-1.5 rounded-lg border border-borderline bg-base px-3 py-1.5 text-xs text-muted hover:text-ink transition"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              <span>Reset</span>
            </button>
          </div>

          <div className="flex items-center gap-3 text-xs">
            <label className="flex items-center gap-1.5 text-muted">
              <span>Fokus</span>
              <DraftNumberInput
                min={1}
                max={120}
                value={config.pomodoro.focus_minutes}
                ariaLabel="Durasi fokus (menit)"
                onCommit={(n) => onAction("pomodoro.control", { focus_minutes: n })}
                className="w-14 rounded-md border border-borderline bg-base px-2 py-1 text-ink font-mono text-xs"
              />
              <span>m</span>
            </label>
            <label className="flex items-center gap-1.5 text-muted">
              <span>Istirahat</span>
              <DraftNumberInput
                min={1}
                max={60}
                value={config.pomodoro.break_minutes}
                ariaLabel="Durasi istirahat (menit)"
                onCommit={(n) => onAction("pomodoro.control", { break_minutes: n })}
                className="w-14 rounded-md border border-borderline bg-base px-2 py-1 text-ink font-mono text-xs"
              />
              <span>m</span>
            </label>
          </div>
        </div>

        <div className="flex items-center justify-between border-t border-borderline/70 pt-2.5 text-xs">
          <div>
            <div className="text-ink font-medium">Flow-Aware Wellness Nudge</div>
            <div className="text-[10px] text-muted">
              Ikon tetes air halus setelah {config.wellness.interval_minutes} menit aktif kontinu
            </div>
          </div>
          <button
            role="switch" aria-checked={config.wellness.enabled} aria-label="Flow-Aware Wellness Nudge"
            onClick={() => onAction("wellness.update", { enabled: !config.wellness.enabled })}
            className={`relative h-5 w-9 shrink-0 rounded-full transition ${
              config.wellness.enabled ? "bg-accent" : "bg-borderline"
            }`}
          >
            <span
              className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
                config.wellness.enabled ? "left-4" : "left-0.5"
              }`}
            />
          </button>
        </div>
      </section>

      {/* 2. Hybrid File Converter */}
      <section className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center gap-2">
          <FolderOutput className="w-4 h-4 text-highlight" />
          <h2 className="text-sm font-medium text-ink">Hybrid File Converter</h2>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 text-xs">
          <div className="flex items-center gap-2">
            <span className="text-muted">Tier 1 Default:</span>
            {["webp", "png", "jpg"].map((fmt) => (
              <button
                key={fmt}
                onClick={() => onAction("converter.update", { default_format: fmt })}
                className={`px-2.5 py-1 rounded-md border uppercase font-mono text-[11px] transition ${
                  config.converter.default_format === fmt
                    ? "border-accent bg-accent/20 text-ink"
                    : "border-borderline bg-base text-muted hover:text-ink"
                }`}
              >
                {fmt}
              </button>
            ))}
          </div>
          <button
            onClick={() =>
              onAction("converter.update", { strip_exif: !config.converter.strip_exif })
            }
            className={`px-2.5 py-1 rounded-md border text-[11px] transition ${
              config.converter.strip_exif
                ? "border-accent bg-accent/20 text-ink"
                : "border-borderline bg-base text-muted"
            }`}
          >
            Strip EXIF: {config.converter.strip_exif ? "ON" : "OFF"}
          </button>
        </div>

        <div className="border-t border-borderline/70 pt-2.5 space-y-2 text-xs">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-ink font-medium">Tier 2 External CLI Sidecar</div>
              <div className="text-[10px] text-muted">
                Tanpa cmd /C, wajib separator --, menolak UNC path
              </div>
            </div>
            <button
              role="switch"
              aria-checked={config.converter.tier2_enabled}
              aria-label="Tier 2 External CLI Sidecar"
              onClick={() =>
                onAction("converter.update", { tier2_enabled: !config.converter.tier2_enabled })
              }
              className={`relative h-5 w-9 shrink-0 rounded-full transition ${
                config.converter.tier2_enabled ? "bg-accent" : "bg-borderline"
              }`}
            >
              <span
                className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
                  config.converter.tier2_enabled ? "left-4" : "left-0.5"
                }`}
              />
            </button>
          </div>
          <div className="flex gap-2">
            <input
              type="text"
              placeholder="filee.exe (KnifeLemon/Filee) atau ffmpeg.exe (opsional)"
              aria-label="Path CLI Tier 2"
              value={cliPathInput}
              onChange={(e) => setCliPathInput(e.target.value)}
              className="flex-1 rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-xs text-ink font-mono placeholder:text-muted/60"
            />
            <button
              onClick={() => onAction("converter.update", { tier2_cli_path: cliPathInput })}
              className="rounded-lg border border-borderline bg-base px-3 py-1.5 text-xs text-ink hover:border-highlight/60 transition"
            >
              Save
            </button>
          </div>
        </div>
      </section>

      {/* 3. Stateless On-Demand AI */}
      <section className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-highlight" />
            <h2 className="text-sm font-medium text-ink">On-Demand AI (Opt-In)</h2>
          </div>
          <button
            role="switch" aria-checked={config.ai.enabled} aria-label="On-Demand AI"
            onClick={() => onAction("ai.update", { enabled: !config.ai.enabled })}
            className={`relative h-5 w-9 shrink-0 rounded-full transition ${
              config.ai.enabled ? "bg-accent" : "bg-borderline"
            }`}
          >
            <span
              className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
                config.ai.enabled ? "left-4" : "left-0.5"
              }`}
            />
          </button>
        </div>

        <div className="grid grid-cols-2 gap-2.5 text-xs">
          <DraftTextInput
            value={config.ai.endpoint_url}
            ariaLabel="Endpoint URL AI"
            onCommit={(v) => onAction("ai.update", { endpoint_url: v })}
            placeholder="http://127.0.0.1:11434/v1/chat/completions"
            className="rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-ink font-mono text-[11px]"
          />
          <DraftTextInput
            value={config.ai.model}
            ariaLabel="Model AI"
            onCommit={(v) => onAction("ai.update", { model: v })}
            placeholder="llama3.2"
            className="rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-ink font-mono text-[11px]"
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
          <div className="flex items-center gap-2">
            <select
              aria-label="Provider AI"
              value={config.ai.provider}
              onChange={(e) => onAction("ai.update", { provider: e.target.value })}
              className="rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-ink text-xs"
            >
              <option value="openai">OpenAI / Ollama Compatible</option>
              <option value="gemini">Google Gemini REST</option>
            </select>
            <button
              onClick={() => onAction("ai.update", { hotkey_enabled: !config.ai.hotkey_enabled })}
              className={`px-2.5 py-1.5 rounded-lg border text-[11px] transition ${
                config.ai.hotkey_enabled
                  ? "border-accent bg-accent/20 text-ink"
                  : "border-borderline bg-base text-muted"
              }`}
            >
              Hotkey Alt+Space: {config.ai.hotkey_enabled ? "ON" : "OFF"}
            </button>
          </div>
          <span className="text-[10px] text-muted flex items-center gap-1">
            <KeyRound className="w-3 h-3 text-highlight" />
            {telemetry.portable_mode
              ? "Portable: env PET_AI_API_KEY"
              : telemetry.ai_key_configured
              ? "Key tersimpan di Credential Manager"
              : "Belum ada key tersimpan"}
          </span>
        </div>

        <div className="flex gap-2">
          <input
            type="password"
            value={apiKeyInput}
            onChange={(e) => setApiKeyInput(e.target.value)}
            placeholder="Masukkan API key (write-only, tidak disimpan di config.toml)"
            aria-label="API key AI"
            className="flex-1 rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-xs text-ink placeholder:text-muted/60"
          />
          <button
            onClick={handleSaveKey}
            className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-ink hover:opacity-90 transition"
          >
            Save Key
          </button>
          {telemetry.ai_key_configured && (
            <button
              onClick={() => onAction("ai.clear_key")}
              className="rounded-lg border border-borderline bg-base px-3 py-1.5 text-xs text-rose-300 hover:border-rose-400/50 transition"
            >
              Clear
            </button>
          )}
        </div>
      </section>

      {/* 4. Hardened Local Webhook API */}
      <section className="rounded-xl border border-borderline bg-surface p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Webhook className="w-4 h-4 text-highlight" />
            <div>
              <h2 className="text-sm font-medium text-ink">Local Webhook API (127.0.0.1)</h2>
              <div className="text-[10px] text-muted">
                Host allowlist, blok CSRF Origin, token 256-bit, max 4 KB
              </div>
            </div>
          </div>
          <button
            role="switch" aria-checked={config.webhook.enabled} aria-label="Local Webhook API"
            onClick={() => onAction("webhook.update", { enabled: !config.webhook.enabled })}
            className={`relative h-5 w-9 shrink-0 rounded-full transition ${
              config.webhook.enabled ? "bg-accent" : "bg-borderline"
            }`}
          >
            <span
              className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
                config.webhook.enabled ? "left-4" : "left-0.5"
              }`}
            />
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2 text-xs">
          <label className="flex items-center gap-1.5 text-muted">
            <span>Port</span>
            <DraftNumberInput
              min={1024}
              max={65535}
              value={config.webhook.port}
              ariaLabel="Port webhook"
              onCommit={(n) => onAction("webhook.update", { port: n })}
              className="w-20 rounded-lg border border-borderline bg-base px-2 py-1 text-ink font-mono text-xs"
            />
          </label>
          <button
            onClick={handleRotateToken}
            className="rounded-lg border border-borderline bg-base px-3 py-1.5 text-xs text-ink hover:border-highlight/60 transition"
          >
            Generate Token
          </button>
          <span className="text-[10px] text-muted">
            {telemetry.webhook_token_configured ? "Token aktif di Credential Manager" : "Belum ada token"}
          </span>
        </div>

        {generatedToken && (
          <div className="flex items-center gap-2 rounded-lg border border-accent/40 bg-base px-2.5 py-2">
            <code className="flex-1 text-[10px] font-mono text-highlight break-all">
              {generatedToken}
            </code>
            <button
              onClick={handleCopyToken}
              className="shrink-0 flex items-center gap-1 rounded-md bg-accent px-2.5 py-1 text-[11px] font-medium text-ink"
            >
              {copiedToken ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
              <span>{copiedToken ? "Copied" : "Copy"}</span>
            </button>
          </div>
        )}
      </section>

      {/* 5. Noctis's Pocket (Oh, Nika!-inspired non-destructive file shelf) */}
      <section className="rounded-xl border border-borderline bg-surface p-4 space-y-2.5">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-medium text-ink">Noctis&apos;s Pocket</h2>
            <div className="text-[10px] text-muted">
              Referensi file cepat tanpa memindahkan file asli ({config.pocket?.length ?? 0} item)
            </div>
          </div>
          <button
            onClick={() => onAction("demo.preview_v095", { mode: "arc" })}
            className="rounded-lg border border-borderline bg-base px-2.5 py-1 text-[11px] text-highlight hover:border-accent/60 transition"
          >
            Preview Arc Menu
          </button>
        </div>
        {config.pocket && config.pocket.length > 0 && (
          <div className="space-y-1.5">
            {config.pocket.map((item) => (
              <div
                key={item.id}
                className="flex items-center justify-between gap-2 rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-xs"
              >
                <span className="truncate text-ink">{item.label}</span>
                <button
                  onClick={() => onAction("pocket.remove", { id: item.id })}
                  className="text-[10px] text-rose-300 hover:text-rose-200 shrink-0"
                >
                  Remove
                </button>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

import { useState } from "react";
import { Plus, ArrowRight, Trash2 } from "lucide-react";
import type { DaemonTelemetry, RuleEntry } from "../types";

interface Props {
  telemetry: DaemonTelemetry;
  onAction: (msgType: string, payload?: Record<string, unknown>) => void;
}

export function RulesView({ telemetry, onAction }: Props) {
  const { rules } = telemetry.config;
  const [adding, setAdding] = useState(false);
  const [cond, setCond] = useState("");
  const [act, setAct] = useState("");
  const [formError, setFormError] = useState<string | null>(null);

  const toggleRule = (id: string) => {
    const updated = rules.map((r) => (r.id === id ? { ...r, enabled: !r.enabled } : r));
    onAction("rules.update", { rules: updated });
  };

  const deleteRule = (id: string) => {
    onAction("rules.update", { rules: rules.filter((r) => r.id !== id) });
  };

  const addRule = () => {
    if (!cond.trim() || !act.trim()) {
      setFormError("Isi kondisi dan aksi dulu sebelum menyimpan rule.");
      return;
    }
    const entry: RuleEntry = {
      id: `custom_${Date.now()}`,
      condition: cond.trim(),
      action: act.trim(),
      enabled: true,
    };
    onAction("rules.update", { rules: [...rules, entry] });
    setCond("");
    setAct("");
    setFormError(null);
    setAdding(false);
  };

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-ink">Rules</h1>
          <p className="text-xs text-muted mt-0.5">
            Visual Rule Builder: atur perilaku otomatis berbasis sensor OS pasif tanpa hook keyboard.
          </p>
        </div>
        <button
          onClick={() => setAdding((v) => !v)}
          className="flex items-center gap-1.5 rounded-lg bg-accent hover:bg-highlight px-3 py-1.5 text-xs font-medium text-ink transition"
        >
          <Plus className="w-3.5 h-3.5" />
          Add Rule
        </button>
      </div>

      {adding && (
        <form
          className="rounded-xl border border-accent bg-surface p-3.5 space-y-2"
          onSubmit={(e) => {
            e.preventDefault();
            addRule();
          }}
        >
          <div className="flex items-center gap-2">
            <input
              value={cond}
              onChange={(e) => setCond(e.target.value)}
              placeholder="Kondisi (mis. Saat malam > 23:00)"
              aria-label="Kondisi rule"
              className="flex-1 rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-xs text-ink outline-none focus:border-accent"
            />
            <ArrowRight className="w-4 h-4 text-muted shrink-0" />
            <input
              value={act}
              onChange={(e) => setAct(e.target.value)}
              placeholder="Aksi (mis. Mode Tidur)"
              aria-label="Aksi rule"
              className="flex-1 rounded-lg border border-borderline bg-base px-2.5 py-1.5 text-xs text-ink outline-none focus:border-accent"
            />
            <button
              type="submit"
              className="rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-ink hover:bg-highlight transition"
            >
              Save
            </button>
          </div>
          {formError && (
            <p role="alert" className="text-[11px] text-rose-300">
              {formError}
            </p>
          )}
        </form>
      )}

      {rules.length === 0 && !adding && (
        <div className="rounded-xl border border-dashed border-borderline bg-surface/60 px-4 py-8 text-center">
          <p className="text-sm font-medium text-ink">Belum ada rule</p>
          <p className="text-xs text-muted mt-1">
            Tambahkan rule pertama dengan tombol Add Rule di kanan atas.
          </p>
        </div>
      )}

      <div className="space-y-2.5">
        {rules.map((r) => (
          <div
            key={r.id}
            className="flex items-center justify-between gap-3 rounded-xl border border-borderline bg-surface px-4 py-3"
          >
            <div className="flex flex-wrap items-center gap-2 text-xs min-w-0">
              <span className="text-muted">Saat</span>
              <span className="rounded-md border border-borderline bg-base px-2.5 py-1 font-medium text-ink">
                {r.condition}
              </span>
              <ArrowRight className="w-3.5 h-3.5 text-highlight shrink-0" />
              <span className="text-muted">Lakukan</span>
              <span className="rounded-md border border-accent/40 bg-accent/15 px-2.5 py-1 font-medium text-highlight">
                {r.action}
              </span>
            </div>

            <div className="flex items-center gap-2 shrink-0">
              <button
                onClick={() => deleteRule(r.id)}
                title="Hapus rule"
                aria-label={`Hapus rule ${r.condition}`}
                className="p-1.5 rounded-lg border border-borderline bg-base text-muted hover:text-rose-400 hover:border-rose-400/50 transition"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={() => toggleRule(r.id)}
                role="switch"
                aria-checked={r.enabled}
                aria-label={`Rule ${r.condition}: ${r.action}`}
                className={`relative h-5 w-9 shrink-0 rounded-full transition ${
                  r.enabled ? "bg-accent" : "bg-borderline"
                }`}
              >
                <span
                  className={`absolute top-0.5 h-4 w-4 rounded-full bg-ink transition-all ${
                    r.enabled ? "left-4" : "left-0.5"
                  }`}
                />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

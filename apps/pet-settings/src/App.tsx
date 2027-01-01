import { useEffect, useRef, useState } from "react";
import { Sliders, Monitor, Cat, Workflow, Wrench } from "lucide-react";
import type { DaemonTelemetry } from "./types";
import { ipcSend } from "./ipc";
import { ControlPhysicsView } from "./views/ControlPhysicsView";
import { MonitorZonesView } from "./views/MonitorZonesView";
import { WardrobeRosterView } from "./views/WardrobeRosterView";
import { RulesView } from "./views/RulesView";
import { UtilitiesView } from "./views/UtilitiesView";

type TabId = "control" | "zones" | "wardrobe" | "rules" | "utilities";

const NAV: { id: TabId; label: string; icon: typeof Sliders }[] = [
  { id: "control", label: "Control & Physics", icon: Sliders },
  { id: "zones", label: "Monitor Zones", icon: Monitor },
  { id: "wardrobe", label: "Wardrobe & Roster", icon: Cat },
  { id: "rules", label: "Rules", icon: Workflow },
  { id: "utilities", label: "Utilities", icon: Wrench },
];

export default function App() {
  const [tab, setTab] = useState<TabId>("control");
  const [telemetry, setTelemetry] = useState<DaemonTelemetry | null>(null);
  // Track where the error came from: a successful background poll must not
  // erase an action error (e.g. a rejected button click at the bottom of a
  // long page) before the user has had a chance to read it.
  const [error, setError] = useState<{ message: string; fromPoll: boolean } | null>(null);
  const mainRef = useRef<HTMLElement | null>(null);

  const callDaemon = async (
    msgType: string,
    payload: Record<string, unknown> = {},
  ): Promise<DaemonTelemetry | null> => {
    const fromPoll = msgType === "state.get";
    try {
      const next = await ipcSend(msgType, payload);
      setTelemetry((prev) => ({
        ...next,
        // registry_packs only arrives in the registry.list reply; the 1.5s
        // state.get poll must not wipe the catalog the user is browsing.
        registry_packs: next.registry_packs ?? prev?.registry_packs,
      }));
      // Any success clears a connection (poll) error; only a successful
      // user action clears an action error.
      setError((prev) => (!prev || prev.fromPoll || !fromPoll ? null : prev));
      return next;
    } catch (err) {
      setError({ message: String(err), fromPoll });
      return null;
    }
  };

  // Each tab is its own page: start at the top instead of inheriting the
  // previous tab's scroll position.
  useEffect(() => {
    mainRef.current?.scrollTo({ top: 0 });
  }, [tab]);

  useEffect(() => {
    void callDaemon("state.get");
    const id = window.setInterval(() => {
      void callDaemon("state.get");
    }, 1500);
    return () => window.clearInterval(id);
  }, []);

  return (
    <div className="flex h-screen w-screen bg-base text-ink overflow-hidden">
      {/* Fixed Slim Left Sidebar */}
      <aside className="w-[216px] shrink-0 flex flex-col justify-between border-r border-borderline bg-surface/85 p-3">
        <div className="space-y-4">
          <div className="flex items-center gap-2.5 px-2 pt-1">
            <div className="h-7 w-7 rounded-lg bg-accent flex items-center justify-center">
              <Cat className="w-4 h-4 text-ink" />
            </div>
            <div className="min-w-0">
              <div className="text-xs font-semibold tracking-tight text-ink truncate">
                Noctis
              </div>
              <div className="text-[10px] text-muted truncate">Control Studio v1.2</div>
            </div>
          </div>

          <nav className="space-y-1">
            {NAV.map((item) => {
              const active = tab === item.id;
              const Icon = item.icon;
              return (
                <button
                  key={item.id}
                  aria-current={active ? "page" : undefined}
                  onClick={() => setTab(item.id)}
                  className={`w-full flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-xs font-medium transition ${
                    active
                      ? "bg-accent/20 text-ink border border-accent/40"
                      : "text-muted hover:text-ink hover:bg-base/50 border border-transparent"
                  }`}
                >
                  <Icon className={`w-4 h-4 ${active ? "text-highlight" : ""}`} />
                  <span className="truncate">{item.label}</span>
                </button>
              );
            })}
          </nav>
        </div>

        {/* Bottom Live Sync Pill */}
        <div className="rounded-lg border border-borderline bg-base px-2.5 py-2 flex items-center gap-2 text-[10px]">
          <span
            className={`h-2 w-2 rounded-full shrink-0 ${
              telemetry ? "bg-emerald-400" : "bg-amber-400"
            }`}
          />
          <span className="text-muted whitespace-nowrap">
            {telemetry ? "Daemon Connected • Live" : "Connecting to daemon..."}
          </span>
        </div>
      </aside>

      {/* Scrollable Right Content Area */}
      <main ref={mainRef} className="flex-1 h-full overflow-y-auto p-5">
        {error && (
          <div
            role="alert"
            className="mb-3 flex items-start justify-between gap-3 rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-xs text-rose-200"
          >
            <span>{error.message}</span>
            <button
              onClick={() => setError(null)}
              aria-label="Tutup pesan error"
              className="shrink-0 text-rose-200/70 hover:text-rose-100"
            >
              ✕
            </button>
          </div>
        )}
        {!telemetry ? (
          <div className="flex h-full items-center justify-center text-sm text-muted">
            Menghubungkan ke <code className="mx-1 text-highlight">pet-daemon</code>...
          </div>
        ) : (
          <>
            {tab === "control" && <ControlPhysicsView telemetry={telemetry} onAction={callDaemon} />}
            {tab === "zones" && <MonitorZonesView telemetry={telemetry} onAction={callDaemon} />}
            {tab === "wardrobe" && <WardrobeRosterView telemetry={telemetry} onAction={callDaemon} />}
            {tab === "rules" && <RulesView telemetry={telemetry} onAction={callDaemon} />}
            {tab === "utilities" && <UtilitiesView telemetry={telemetry} onAction={callDaemon} />}
          </>
        )}
      </main>
    </div>
  );
}

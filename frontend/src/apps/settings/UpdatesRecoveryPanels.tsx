import { useEffect, useState, type FormEvent } from "react";
import { HelpButton } from "../../components/HelpGuide";
import { Icon } from "../../components/icons";
import { Notice, OutputConsole, type ConfirmRequest } from "../../components/ui";
import { Switch } from "../../installer/InstallerShell";
import { api, errorMessage } from "../../lib/api";
import { openSocket } from "../../lib/socket";
import type { RunEvent } from "../../lib/types";

interface SlotInfo {
  name: string;
  class: string;
  device: string;
  bootname: string | null;
  state: string;
  bootStatus: string;
  bundleVersion: string | null;
  installedTimestamp: string | null;
  sha256: string | null;
}

interface AbUpdatesStatus {
  version: string;
  settings: {
    channel: "stable" | "beta";
    autoUpdates: boolean;
    maintenanceWindow: string;
  };
  rauc: {
    available: boolean;
    compatible: string | null;
    bootedSlot: string | null;
    primarySlot: string | null;
    slots: SlotInfo[];
    note: string | null;
  };
  lastFailureLog: string | null;
}

interface RescueHealthReport {
  healthy: boolean;
  markedGood: boolean;
  checks: { id: string; label: string; ok: boolean; detail: string }[];
}

export function AbUpdatesPanel({ onConfirm }: { onConfirm: (c: ConfirmRequest) => void }) {
  const [data, setData] = useState<AbUpdatesStatus | null>(null);
  const [bundle, setBundle] = useState("");
  const [running, setRunning] = useState(false);
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const load = () => {
    void api<AbUpdatesStatus>("/system/ab-updates").then(setData, (e) => setMsg({ ok: false, text: errorMessage(e) }));
  };
  useEffect(load, []);

  async function saveSettings(next: AbUpdatesStatus["settings"]) {
    setMsg(null);
    try {
      const saved = await api<AbUpdatesStatus["settings"]>("/system/ab-updates/settings", {
        method: "PUT",
        body: next,
      });
      setData((prev) => (prev ? { ...prev, settings: saved } : prev));
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    }
  }

  function installBundle(e: FormEvent) {
    e.preventDefault();
    if (!bundle.trim()) return;
    setRunning(true);
    setLines([]);
    setMsg(null);
    const ws = openSocket(`/system/ab-updates/install?bundle=${encodeURIComponent(bundle.trim())}`);
    ws.onmessage = (ev) => {
      const parsed = JSON.parse(ev.data as string) as RunEvent;
      if (parsed.type === "line") {
        setLines((prev) => [...prev.slice(-1500), { stream: parsed.stream === "stderr" ? "stdout" : parsed.stream, text: parsed.text }]);
      } else if (parsed.type === "done") {
        setMsg({
          ok: parsed.code === 0,
          text:
            parsed.code === 0
              ? "Update staged into the spare OS slot. Restart to boot the new version."
              : `RAUC exited with code ${parsed.code}. Current slot is untouched.`,
        });
      } else if (parsed.type === "error") {
        setMsg({ ok: false, text: parsed.message });
      }
    };
    ws.onclose = () => {
      setRunning(false);
      load();
    };
  }

  function rollback() {
    onConfirm({
      title: "Switch to previous OS version?",
      body: "Marks the inactive A/B slot as the next boot target. Restart to boot back into the previous version.",
      confirmLabel: "Schedule rollback",
      run: async () => {
        const res = await api<{ message: string }>("/system/ab-updates/rollback", { method: "POST" });
        setMsg({ ok: true, text: res.message });
        load();
      },
    });
  }

  return (
    <section className="card flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="flex size-9 items-center justify-center rounded-xl bg-teal-soft text-teal">
            <Icon name="download" size={18} />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Transactional A/B OS Updates (RAUC)</h2>
              <HelpButton topic="abUpdates" size="sm" />
            </div>
            <p className="text-xs text-muted">
              Feather OS {data?.version ?? ""} · writes to the spare slot with automatic boot-count rollback
            </p>
          </div>
        </div>
        {data && (
          <div className="seg" role="group" aria-label="Release channel">
            {(["stable", "beta"] as const).map((ch) => (
              <button
                key={ch}
                type="button"
                aria-pressed={data.settings.channel === ch}
                onClick={() => void saveSettings({ ...data.settings, channel: ch })}
                className="capitalize"
              >
                {ch}
              </button>
            ))}
          </div>
        )}
      </div>

      {msg && <Notice tone={msg.ok ? "ok" : "error"}>{msg.text}</Notice>}

      {data && !data.rauc.available && (
        <div className="rounded-2xl bg-subtle p-3.5 text-xs text-muted">
          {data.rauc.note ?? "RAUC A/B slots are active on image-based Feather OS installs."}
        </div>
      )}

      {data && data.rauc.slots.length > 0 && (
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          {data.rauc.slots.map((s) => {
            const good = s.bootStatus === "good";
            const bad = s.bootStatus === "bad";
            return (
              <div
                key={s.name}
                className={`flex items-center gap-3 rounded-2xl p-3.5 ${
                  bad ? "bg-rose-soft" : good ? "bg-green-soft" : "bg-subtle"
                }`}
              >
                <span className="chip bg-surface text-ink">{s.bootname ?? s.class}</span>
                <div className="min-w-0 flex-1">
                  <div className="text-sm font-semibold">
                    {s.bundleVersion ?? s.name} {s.state === "booted" ? "· booted" : ""}
                  </div>
                  <div className="truncate font-mono text-[11px] text-muted">{s.device}</div>
                </div>
                <span
                  className={`chip ${
                    bad ? "bg-surface text-rose" : good ? "bg-surface text-green-ink" : "bg-slate-soft text-body"
                  }`}
                >
                  {s.bootStatus}
                </span>
              </div>
            );
          })}
        </div>
      )}

      {data && (
        <div className="flex items-center justify-between border-t border-line-soft pt-3 text-sm">
          <div>
            <div className="font-semibold">Automatic security updates</div>
            <div className="text-xs text-muted">
              Stages signed bundles at {data.settings.maintenanceWindow}; rolls back automatically if health check fails
            </div>
          </div>
          <Switch
            checked={data.settings.autoUpdates}
            onChange={(v) => void saveSettings({ ...data.settings, autoUpdates: v })}
            label="Automatic updates"
          />
        </div>
      )}

      <form onSubmit={installBundle} className="flex flex-wrap items-end gap-2.5 border-t border-line-soft pt-3">
        <label className="field min-w-[260px] flex-1">
          <span>Install signed update bundle (`.raucb` HTTPS URL or `/DATA/...` path)</span>
          <input
            type="text"
            className="font-mono text-xs"
            value={bundle}
            onChange={(e) => setBundle(e.target.value)}
            placeholder="/DATA/Downloads/feather-os-0.2.0-amd64.raucb"
          />
        </label>
        <button type="submit" className="btn btn-sm h-[46px]!" disabled={running || !bundle.trim()}>
          {running ? "Staging…" : "Stage update"}
        </button>
        <button type="button" className="btn btn-secondary btn-sm h-[46px]!" onClick={rollback}>
          Rollback slot
        </button>
      </form>

      {(running || lines.length > 0) && <OutputConsole lines={lines} height={200} />}
    </section>
  );
}

/**
 * Feather Recovery & Rescue view (matching design/mockups/Install14Recovery.html).
 */
export function RecoveryRescuePanel({ onConfirm }: { onConfirm: (c: ConfirmRequest) => void }) {
  const [ab, setAb] = useState<AbUpdatesStatus | null>(null);
  const [rescue, setRescue] = useState<RescueHealthReport | null>(null);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const load = () => {
    void api<AbUpdatesStatus>("/system/ab-updates").then(setAb).catch(() => {});
  };
  useEffect(load, []);

  async function runRescueCheck() {
    setBusy(true);
    setMsg(null);
    try {
      const report = await api<RescueHealthReport>("/recovery/rescue-check", { method: "POST" });
      setRescue(report);
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  }

  async function downloadSupportBundle() {
    setMsg(null);
    const res = await fetch("/api/v1/recovery/support-bundle", {
      method: "POST",
      credentials: "same-origin",
    });
    if (!res.ok) {
      setMsg({ ok: false, text: "Failed to build support bundle." });
      return;
    }
    const text = await res.text();
    const blob = new Blob([text], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "feather-support-bundle.txt";
    a.click();
    URL.revokeObjectURL(url);
    setMsg({ ok: true, text: "Redacted support bundle downloaded (secrets stripped)." });
  }

  function resetNetwork() {
    onConfirm({
      title: "Reset network to DHCP?",
      body: "Removes custom static IP overrides so all Ethernet interfaces fall back to DHCP. Your data and apps stay untouched.",
      confirmLabel: "Reset network",
      danger: true,
      run: async () => {
        await api("/recovery/reset-network", { method: "POST" });
        setMsg({ ok: true, text: "Network interfaces reset to DHCP." });
      },
    });
  }

  function rollback() {
    onConfirm({
      title: "Start previous OS version?",
      body: "Schedules the other A/B slot for next boot.",
      confirmLabel: "Schedule rollback",
      run: async () => {
        const res = await api<{ message: string }>("/system/ab-updates/rollback", { method: "POST" });
        setMsg({ ok: true, text: res.message });
      },
    });
  }

  return (
    <div className="flex flex-col gap-5">
      {ab?.lastFailureLog && (
        <section className="card flex flex-wrap items-center justify-between gap-3 border-amber/30 bg-amber-soft">
          <div className="text-sm text-amber-ink">
            <strong>Previous update failed its boot health check.</strong> Feather automatically kept your known-good slot safe.
          </div>
          <button type="button" className="btn btn-sm" onClick={rollback}>
            Start previous version
          </button>
        </section>
      )}

      {msg && <Notice tone={msg.ok ? "ok" : "error"}>{msg.text}</Notice>}

      <div className="grid grid-cols-1 items-start gap-5 xl:grid-cols-[1.5fr_1fr]">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => void runRescueCheck()}
            className="card flex flex-col items-start gap-1.5 text-left transition-colors hover:border-ink/30"
          >
            <span className="chip bg-teal-soft text-teal">Feather Rescue</span>
            <div className="mt-1 font-semibold">Run boot health check</div>
            <div className="text-xs text-muted">Verify agent, web service, networkd and slot status</div>
          </button>

          <button
            type="button"
            onClick={rollback}
            className="card flex flex-col items-start gap-1.5 text-left transition-colors hover:border-ink/30"
          >
            <span className="chip bg-amber-soft text-amber-ink">A/B Rollback</span>
            <div className="mt-1 font-semibold">Start previous version</div>
            <div className="text-xs text-muted">Switch boot target back to the spare known-good slot</div>
          </button>

          <button
            type="button"
            onClick={resetNetwork}
            className="card flex flex-col items-start gap-1.5 text-left transition-colors hover:border-ink/30"
          >
            <span className="chip bg-blue-soft text-blue">Network</span>
            <div className="mt-1 font-semibold">Reset network to DHCP</div>
            <div className="text-xs text-muted">Clear custom static IP units while keeping everything else</div>
          </button>

          <button
            type="button"
            onClick={() => void downloadSupportBundle()}
            className="card flex flex-col items-start gap-1.5 text-left transition-colors hover:border-ink/30"
          >
            <span className="chip bg-violet-soft text-violet">Diagnostics</span>
            <div className="mt-1 font-semibold">Export support bundle</div>
            <div className="text-xs text-muted">Boot logs, RAUC status & disk layout with secrets redacted</div>
          </button>
        </div>

        <aside className="flex flex-col gap-4">
          <section className="card">
            <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Boot slots</h2>
            <HelpButton topic="recovery" size="sm" />
          </div>
            {ab?.rauc.available && ab.rauc.slots.length > 0 ? (
              <div className="mt-3 flex flex-col gap-2">
                {ab.rauc.slots.map((s) => (
                  <div key={s.name} className="flex items-center justify-between rounded-xl bg-subtle px-3 py-2.5 text-xs">
                    <span className="font-semibold">
                      Slot {s.bootname ?? s.name} · {s.bundleVersion ?? s.state}
                    </span>
                    <span className={`chip ${s.bootStatus === "good" ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                      {s.bootStatus}
                    </span>
                  </div>
                ))}
              </div>
            ) : (
              <p className="mt-2 text-xs text-muted">
                {ab?.rauc.note ?? "Boot slot details appear on RAUC-managed Feather OS images."}
              </p>
            )}
          </section>

          {rescue && (
            <section className="overflow-hidden rounded-[22px] border border-ink bg-ink text-[#D9DCD4]">
              <div className="flex items-center justify-between border-b border-[#2A2D34] px-4 py-3 text-xs font-semibold text-white">
                <span>Rescue health check</span>
                <span className={`chip ${rescue.healthy ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                  {rescue.healthy ? "Healthy" : "Degraded"}
                </span>
              </div>
              <div className="space-y-1.5 p-4 font-mono text-[11.5px]">
                {rescue.checks.map((c) => (
                  <div key={c.id} className={c.ok ? "text-[#7FD1A8]" : "text-[#F29CB0]"}>
                    {c.ok ? "✓" : "✗"} {c.label} — {c.detail}
                  </div>
                ))}
              </div>
            </section>
          )}

          <section className="card text-xs text-muted">
            <strong className="text-ink">Also on the recovery USB.</strong> Hold Esc at power-on or boot the Feather
            Recovery USB to access these tools even if the system disk fails.
          </section>
        </aside>
      </div>
    </div>
  );
}

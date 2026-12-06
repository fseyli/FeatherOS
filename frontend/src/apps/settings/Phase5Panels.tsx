import { useCallback, useEffect, useState, type FormEvent } from "react";
import { HelpButton } from "../../components/HelpGuide";
import { Icon } from "../../components/icons";
import { EmptyState, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";

// ---------------------------------------------------------------------------
// 1. Maintenance Windows & Energy Scheduling
// ---------------------------------------------------------------------------

interface MaintenanceWindow {
  startHour: number;
  endHour: number;
  energyMode: string;
  rtcwakeEnabled: boolean;
  wakeHour: number;
  shutdownHour: number;
  enabled: boolean;
}

export function EnergyMaintenancePanel() {
  const [cfg, setCfg] = useState<MaintenanceWindow | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  useEffect(() => {
    void api<MaintenanceWindow>("/phase5/energy")
      .then(setCfg)
      .catch((e: unknown) => setMsg({ tone: "error", text: errorMessage(e) }));
  }, []);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!cfg) return;
    setBusy(true);
    setMsg(null);
    try {
      await api("/phase5/energy", { method: "PUT", body: cfg });
      setMsg({ tone: "ok", text: "Maintenance window and energy schedule saved." });
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };

  if (!cfg) return <div className="card h-40 animate-pulse" />;

  return (
    <section className="card flex flex-col gap-4">
      <div>
        <div className="flex items-center gap-2">
          <h2 className="font-display text-base font-bold">Maintenance windows &amp; energy scheduling</h2>
          <HelpButton topic="energy" size="sm" />
        </div>
        <p className="text-xs text-muted">Keep scrubs, updates, backup verification, and heavy jobs inside quiet off-peak hours</p>
      </div>
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
      <form onSubmit={(e) => void save(e)} className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
        <label className="field">
          Maintenance window start (0–23)
          <input type="number" min={0} max={23} value={cfg.startHour} onChange={(e) => setCfg({ ...cfg, startHour: Number(e.target.value) })} />
        </label>
        <label className="field">
          Maintenance window end (0–23)
          <input type="number" min={0} max={23} value={cfg.endHour} onChange={(e) => setCfg({ ...cfg, endHour: Number(e.target.value) })} />
        </label>
        <label className="field sm:col-span-2">
          Energy scheduling mode
          <select value={cfg.energyMode} onChange={(e) => setCfg({ ...cfg, energyMode: e.target.value })}>
            <option value="balanced">Balanced (default)</option>
            <option value="quiet_day">Quiet by day, heavy maintenance at night</option>
            <option value="night_heavy">Batch scrubs &amp; backups overnight only</option>
            <option value="offpeak_only">Off-peak electricity window only</option>
          </select>
        </label>
        <label className="flex items-center gap-2.5 text-[13px] text-body sm:col-span-2">
          <input
            type="checkbox"
            className="size-4 accent-teal"
            checked={cfg.rtcwakeEnabled}
            onChange={(e) => setCfg({ ...cfg, rtcwakeEnabled: e.target.checked })}
          />
          Enable scheduled RTC wake / clean nightly shutdown (Linux `rtcwake`)
        </label>
        {cfg.rtcwakeEnabled && (
          <>
            <label className="field">
              Wake hour (0–23)
              <input type="number" min={0} max={23} value={cfg.wakeHour} onChange={(e) => setCfg({ ...cfg, wakeHour: Number(e.target.value) })} />
            </label>
            <label className="field">
              Shutdown hour (0–23)
              <input type="number" min={0} max={23} value={cfg.shutdownHour} onChange={(e) => setCfg({ ...cfg, shutdownHour: Number(e.target.value) })} />
            </label>
          </>
        )}
        <div className="flex justify-end sm:col-span-2">
          <button type="submit" className="btn btn-sm" disabled={busy} aria-busy={busy}>
            {busy ? "Saving…" : "Save schedule"}
          </button>
        </div>
      </form>
    </section>
  );
}

// ---------------------------------------------------------------------------
// 2. Ransomware Tripwire Canaries & Storage Tiering
// ---------------------------------------------------------------------------

interface CanaryRecord {
  id: number;
  sharePath: string;
  canaryRelpath: string;
  status: string;
  lastCheckedAt: number | null;
}

interface TierPolicy {
  id: number;
  name: string;
  hotPath: string;
  coldPath: string;
  minAgeDays: number;
  minSizeMb: number;
  dryRun: boolean;
  lastSummary: string | null;
}

export function TripwiresTieringPanel() {
  const [canaries, setCanaries] = useState<CanaryRecord[]>([]);
  const [policies, setPolicies] = useState<TierPolicy[]>([]);
  const [sharePath, setSharePath] = useState("/");
  const [tierName, setTierName] = useState("");
  const [hotPath, setHotPath] = useState("/");
  const [coldPath, setColdPath] = useState("/");
  const [minAgeDays, setMinAgeDays] = useState(30);
  const [minSizeMb, setMinSizeMb] = useState(50);
  const [dryRun, setDryRun] = useState(true);
  const [msg, setMsg] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const [c, t] = await Promise.all([
        api<{ canaries: CanaryRecord[] }>("/phase5/canaries"),
        api<{ policies: TierPolicy[] }>("/phase5/tiering"),
      ]);
      setCanaries(c.canaries);
      setPolicies(t.policies);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const plant = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      const res = await api<{ canaryFile: string; sharePath: string }>("/phase5/canaries", {
        method: "POST",
        body: { sharePath: sharePath.trim() },
      });
      setMsg({ tone: "ok", text: `Planted tripwire ${res.canaryFile} in ${res.sharePath}.` });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  const addTier = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      await api("/phase5/tiering", {
        method: "POST",
        body: { name: tierName.trim(), hotPath: hotPath.trim(), coldPath: coldPath.trim(), minAgeDays, minSizeMb, dryRun },
      });
      setTierName("");
      setMsg({ tone: "ok", text: "Storage tiering policy created." });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  return (
    <div className="flex flex-col gap-5">
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}

      {/* Ransomware Canaries */}
      <section className="card flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Ransomware tripwire canaries</h2>
              <HelpButton topic="tripwires" size="sm" />
            </div>
            <p className="text-xs text-muted">Hidden SHA-256 verified decoy files in shares — any tamper fires an immediate critical alert</p>
          </div>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={async () => {
              const r = await api<{ armed: number; triggered: number }>("/phase5/canaries/verify", { method: "POST" });
              setMsg({
                tone: r.triggered > 0 ? "error" : "ok",
                text: `Verified canaries: ${r.armed} armed, ${r.triggered} triggered/missing.`,
              });
              await load();
            }}
          >
            Verify all now
          </button>
        </div>

        <form onSubmit={(e) => void plant(e)} className="flex flex-wrap items-end gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-3.5">
          <label className="field min-w-[220px] flex-1">
            Folder path under /DATA
            <input value={sharePath} onChange={(e) => setSharePath(e.target.value)} placeholder="/Media" required spellCheck={false} />
          </label>
          <button type="submit" className="btn btn-sm">Plant canary</button>
        </form>

        {canaries.length > 0 && (
          <div className="flex flex-col divide-y divide-line-soft">
            {canaries.map((c) => (
              <div key={c.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div>
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-xs font-semibold text-ink">{c.sharePath}</span>
                    <span className={`chip ${c.status === "armed" ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                      {c.status}
                    </span>
                  </div>
                  <div className="font-mono text-xs text-muted">{c.canaryRelpath}</div>
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose!"
                  onClick={async () => {
                    await api(`/phase5/canaries/${c.id}`, { method: "DELETE" });
                    await load();
                  }}
                >
                  Remove
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Storage Tiering */}
      <section className="card flex flex-col gap-4">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Storage tiering (Hot → Cold)</h2>
            <HelpButton topic="tripwires" size="sm" />
          </div>
          <p className="text-xs text-muted">Move aging large files from fast NVMe/SSD folders to archival HDD folders (dry-run by default)</p>
        </div>

        <form onSubmit={(e) => void addTier(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-3">
          <label className="field">
            Policy name
            <input value={tierName} onChange={(e) => setTierName(e.target.value)} placeholder="Archive old downloads" required />
          </label>
          <label className="field">
            Hot folder (/DATA relative)
            <input value={hotPath} onChange={(e) => setHotPath(e.target.value)} placeholder="/Downloads" required spellCheck={false} />
          </label>
          <label className="field">
            Cold folder (/DATA relative)
            <input value={coldPath} onChange={(e) => setColdPath(e.target.value)} placeholder="/Archive" required spellCheck={false} />
          </label>
          <label className="field">
            Min age (days)
            <input type="number" min={0} value={minAgeDays} onChange={(e) => setMinAgeDays(Number(e.target.value))} />
          </label>
          <label className="field">
            Min size (MB)
            <input type="number" min={0} value={minSizeMb} onChange={(e) => setMinSizeMb(Number(e.target.value))} />
          </label>
          <label className="flex items-center gap-2 self-end pb-2 text-xs text-body">
            <input type="checkbox" className="size-4 accent-teal" checked={dryRun} onChange={(e) => setDryRun(e.target.checked)} />
            Dry-run preview only
          </label>
          <div className="flex justify-end sm:col-span-3">
            <button type="submit" className="btn btn-sm">Add tiering policy</button>
          </div>
        </form>

        {policies.length > 0 && (
          <div className="flex flex-col divide-y divide-line-soft">
            {policies.map((p) => (
              <div key={p.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div>
                  <div className="flex items-center gap-2">
                    <span className="font-semibold text-ink">{p.name}</span>
                    <span className="chip bg-slate-soft text-body">{p.dryRun ? "Dry-run" : "Move"}</span>
                  </div>
                  <div className="font-mono text-xs text-muted">
                    {p.hotPath} → {p.coldPath} (≥ {p.minAgeDays}d, ≥ {p.minSizeMb} MB)
                  </div>
                  {p.lastSummary && <div className="text-xs text-body">{p.lastSummary}</div>}
                </div>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={async () => {
                      const r = await api<{ summary: string }>(`/phase5/tiering/${p.id}/run`, { method: "POST" });
                      setMsg({ tone: "ok", text: r.summary });
                      await load();
                    }}
                  >
                    Run now
                  </button>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm text-rose!"
                    onClick={async () => {
                      await api(`/phase5/tiering/${p.id}`, { method: "DELETE" });
                      await load();
                    }}
                  >
                    Delete
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 3. HA Replication, Feather Lab & Optional Local AI
// ---------------------------------------------------------------------------

interface HaRule {
  lastSeenAt: number | null;
  lastSyncAt: number | null;
  id: number;
  name: string;
  peerName: string;
  sourcePath: string;
  targetPath: string;
  schedule: string;
  mode: string;
  lastStatus: string;
  lastSummary: string | null;
}

interface LabSandbox {
  id: number;
  name: string;
  sourceStack: string;
  sandboxStack: string;
  status: string;
  notes: string | null;
}

interface LocalAiStatus {
  sysextInstalled: boolean;
  runtimeReachable: boolean;
  endpoint: string;
  models: string[];
  note: string;
}

export function HaLabAiPanel() {
  const [ha, setHa] = useState<HaRule[]>([]);
  const [peers, setPeers] = useState<{ id: number; name: string }[]>([]);
  const [lab, setLab] = useState<LabSandbox[]>([]);
  const [ai, setAi] = useState<LocalAiStatus | null>(null);
  const [labName, setLabName] = useState("");
  const [sourceStack, setSourceStack] = useState("");
  const [msg, setMsg] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const [h, l, a, mesh] = await Promise.all([
        api<{ replications: HaRule[] }>("/phase5/ha"),
        api<{ sandboxes: LabSandbox[] }>("/phase5/lab"),
        api<LocalAiStatus>("/phase5/ai"),
        api<{ peers: { id: number; name: string }[] }>("/mesh/peers"),
      ]);
      setHa(h.replications);
      setPeers(mesh.peers);
      setLab(l.sandboxes);
      setAi(a);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
    const interval = window.setInterval(() => void load(), 15000);
    return () => window.clearInterval(interval);
  }, [load]);

  const createReplication = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const values = new FormData(form);
    try {
      await api("/phase5/ha", { body: {
        name: values.get("name"),
        peerId: Number(values.get("peer")),
        sourcePath: values.get("source"),
        targetPath: values.get("target"),
        schedule: values.get("schedule"),
        mode: "restic_sync",
      } });
      form.reset();
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  const cloneLab = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      const res = await api<{ sandboxStack: string }>("/phase5/lab/clone", {
        method: "POST",
        body: { name: labName.trim(), sourceStack: sourceStack.trim() },
      });
      setLabName("");
      setSourceStack("");
      setMsg({ tone: "ok", text: `Cloned isolated canary stack \`${res.sandboxStack}\` (host ports stripped for safe testing).` });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  return (
    <div className="flex flex-col gap-5">
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}

      {/* Feather Lab */}
      <section className="card flex flex-col gap-4">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Feather Lab (Canary App Sandboxes)</h2>
            <HelpButton topic="halab" size="sm" />
          </div>
          <p className="text-xs text-muted">Clone any Compose stack into an isolated `lab-*` sandbox to test upgrades before promoting back to production</p>
        </div>

        <form onSubmit={(e) => void cloneLab(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-2">
          <label className="field">
            Source stack name
            <input value={sourceStack} onChange={(e) => setSourceStack(e.target.value)} placeholder="e.g. jellyfin" required />
          </label>
          <label className="field">
            Sandbox label
            <input value={labName} onChange={(e) => setLabName(e.target.value)} placeholder="e.g. upgrade-test" required />
          </label>
          <div className="flex justify-end sm:col-span-2">
            <button type="submit" className="btn btn-sm">
              <Icon name="plus" size={14} /> Clone canary sandbox
            </button>
          </div>
        </form>

        {lab.length === 0 ? (
          <EmptyState icon="box" title="No active lab sandboxes">
            Clone a Compose stack above to test configuration or image updates safely.
          </EmptyState>
        ) : (
          <div className="flex flex-col divide-y divide-line-soft">
            {lab.map((s) => (
              <div key={s.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div>
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-xs font-bold text-ink">{s.sandboxStack}</span>
                    <span className="chip bg-slate-soft text-body">from {s.sourceStack}</span>
                    <span className={`chip ${s.status === "promoted" ? "bg-green-soft text-green-ink" : "bg-blue-soft text-blue"}`}>
                      {s.status}
                    </span>
                  </div>
                </div>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={async () => {
                      await api(`/phase5/lab/${s.id}/promote`, { method: "POST" });
                      setMsg({ tone: "ok", text: `Promoted ${s.sandboxStack} -> ${s.sourceStack} (previous revision saved for rollback).` });
                      await load();
                    }}
                  >
                    Promote
                  </button>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm text-rose!"
                    onClick={async () => {
                      await api(`/phase5/lab/${s.id}`, { method: "DELETE" });
                      await load();
                    }}
                  >
                    Discard
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* HA Replication */}
      <section className="card flex flex-col gap-3">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">HA &amp; Multi-Node Replication</h2>
            <HelpButton topic="halab" size="sm" />
          </div>
          <p className="text-xs text-muted">Send restic snapshots to registered Feather repositories and check peer availability.</p>
        </div>
        {peers.length > 0 && (
          <form onSubmit={createReplication} className="grid gap-3 sm:grid-cols-2">
            <label className="field">Name<input name="name" required maxLength={64}/></label>
            <label className="field">Feather Mesh peer<select name="peer">{peers.map(peer => <option key={peer.id} value={peer.id}>{peer.name}</option>)}</select></label>
            <label className="field">Source path<input name="source" required placeholder="/DATA/Documents"/></label>
            <label className="field">Registered Feather repository<input name="target" required placeholder="rest:https://peer.example/repo"/></label>
            <label className="field">Schedule<select name="schedule"><option value="manual">Manual</option><option value="hourly">Hourly</option><option value="daily">Daily</option><option value="weekly">Weekly</option></select></label>
            <button className="btn self-end">Add replication rule</button>
          </form>
        )}
        {ha.length === 0 ? (
          <p className="text-sm text-muted">No HA replication schedules configured yet. Pair a remote node in Feather Mesh first.</p>
        ) : (
          <div className="flex flex-col divide-y divide-line-soft">
            {ha.map((r) => (
              <div key={r.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div>
                  <div className="flex items-center gap-2">
                    <span className="font-semibold text-ink">{r.name}</span>
                    <span className="chip bg-slate-soft text-body">{r.mode} → {r.peerName}</span>
                    <span className="chip bg-slate-soft text-body">{r.lastStatus}</span>
                  </div>
                  <div className="text-xs text-muted">Peer last seen {r.lastSeenAt ? new Date(r.lastSeenAt * 1000).toLocaleString() : "never"} · Last completed transfer {r.lastSyncAt ? new Date(r.lastSyncAt * 1000).toLocaleString() : "never"}</div>
                  {r.lastSummary && <div className="text-xs text-muted">{r.lastSummary}</div>}
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={async () => {
                    try {
                      const res = await api<{ status: string; summary: string }>("/phase5/ha/" + r.id + "/sync", { method: "POST" });
                      setMsg({ tone: res.status === "failed" ? "error" : "ok", text: res.summary });
                      await load();
                    } catch (err) {
                      setMsg({ tone: "error", text: errorMessage(err) });
                    }
                  }}
                >
                  {r.mode === "restic_sync" ? "Sync now" : "Check peer"}
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Optional Local AI */}
      <section className="card flex flex-col gap-3">
        <div className="flex items-center justify-between">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Optional Local AI Runtime</h2>
              <HelpButton topic="halab" size="sm" />
            </div>
            <p className="text-xs text-muted">Strictly opt-in via `feather-ai` sysext or local Ollama endpoint — zero bloat in base OS</p>
          </div>
          <span className={`chip ${ai?.runtimeReachable ? "bg-green-soft text-green-ink" : "bg-slate-soft text-muted"}`}>
            {ai?.runtimeReachable ? "Online" : "Not running"}
          </span>
        </div>
        {ai && (
          <>
            <p className="text-xs text-muted">{ai.note}</p>
            {ai.models.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {ai.models.map((m) => (
                  <span key={m} className="chip bg-teal-soft font-mono text-teal">{m}</span>
                ))}
              </div>
            )}
          </>
        )}
      </section>
    </div>
  );
}

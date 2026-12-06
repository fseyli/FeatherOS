import { useCallback, useEffect, useState, type FormEvent } from "react";
import { HelpButton } from "../../components/HelpGuide";
import { Icon } from "../../components/icons";
import { EmptyState, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";

// ---------------------------------------------------------------------------
// 1. Feather Flow Automation Panel
// ---------------------------------------------------------------------------

interface FlowRule {
  id: number;
  name: string;
  triggerKind: string;
  triggerConfig: string;
  actionKind: string;
  actionConfig: string;
  enabled: boolean;
  lastRunAt: number | null;
  lastStatus: string;
  lastOutput: string | null;
}

export function FlowPanel() {
  const [flows, setFlows] = useState<FlowRule[]>([]);
  const [name, setName] = useState("");
  const [triggerKind, setTriggerKind] = useState("schedule");
  const [actionKind, setActionKind] = useState("doctor_diagnose");
  const [actionConfig, setActionConfig] = useState("{}");
  // Arrival triggers: which phone, and arriving or leaving.
  const [presenceWhen, setPresenceWhen] = useState("arrive");
  const [presenceDevice, setPresenceDevice] = useState("");
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await api<{ flows: FlowRule[] }>("/flows");
      setFlows(res.flows);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const add = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      await api("/flows", {
        method: "POST",
        body: {
          name: name.trim(),
          triggerKind,
          triggerConfig: triggerKind === "presence" ? JSON.stringify({ when: presenceWhen, device: presenceDevice.trim() }) : "{}",
          actionKind,
          actionConfig,
        },
      });
      setName("");
      setMsg({ tone: "ok", text: "Automation flow saved." });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  return (
    <section className="card flex flex-col gap-4">
      <div>
        <div className="flex items-center gap-2">
          <h2 className="font-display text-base font-bold">Feather Flow automation</h2>
          <HelpButton topic="flow" size="sm" />
        </div>
        <p className="text-xs text-muted">Trigger health checks, metric pruning, webhooks, or events on schedule or demand</p>
      </div>
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
      <form onSubmit={(e) => void add(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-2">
        <label className="field">
          Flow name
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Nightly Doctor check" required />
        </label>
        <label className="field">
          Trigger
          <select value={triggerKind} onChange={(e) => setTriggerKind(e.target.value)}>
            <option value="schedule">Schedule</option>
            <option value="event">System event</option>
            <option value="threshold">Threshold</option>
            <option value="webhook">Incoming webhook</option>
            <option value="presence">A phone arrives home / leaves</option>
          </select>
        </label>
        {triggerKind === "presence" && (
          <>
            <label className="field">
              When
              <select value={presenceWhen} onChange={(e) => setPresenceWhen(e.target.value)}>
                <option value="arrive">Arrives home (joins the home network)</option>
                <option value="leave">Leaves home</option>
              </select>
            </label>
            <label className="field">
              Which phone (part of its name; empty = any)
              <input value={presenceDevice} onChange={(e) => setPresenceDevice(e.target.value)} placeholder="samsung" />
            </label>
            <p className="text-xs text-muted sm:col-span-2">
              Phones report only home or away (no location), when the Feather app is open and about every 15 minutes in the background.
            </p>
          </>
        )}
        <label className="field">
          Action
          <select value={actionKind} onChange={(e) => setActionKind(e.target.value)}>
            <option value="doctor_diagnose">Run Feather Doctor check</option>
            <option value="event_log">Record timeline event</option>
            <option value="prune_metrics">Prune old metrics</option>
            <option value="webhook_post">POST webhook URL</option>
            <option value="backup_trigger">Start backups (all, or listed jobIds)</option>
            <option value="wake_on_lan">Wake a PC (Wake-on-LAN, give its mac)</option>
          </select>
        </label>
        <label className="field">
          Action config JSON
          <input value={actionConfig} onChange={(e) => setActionConfig(e.target.value)} placeholder='{"url":"https://..."}' spellCheck={false} />
        </label>
        <div className="flex justify-end sm:col-span-2">
          <button type="submit" className="btn btn-sm">
            <Icon name="plus" size={14} /> Add flow
          </button>
        </div>
      </form>

      {flows.length === 0 ? (
        <EmptyState icon="power" title="No automation flows yet">
          Create a rule above to automate maintenance, alerts, or webhooks.
        </EmptyState>
      ) : (
        <div className="flex flex-col divide-y divide-line-soft">
          {flows.map((f) => (
            <div key={f.id} className="flex flex-wrap items-center justify-between gap-3 py-3 text-sm">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-semibold text-ink">{f.name}</span>
                  <span className="chip bg-slate-soft text-body">{f.triggerKind} → {f.actionKind}</span>
                  <span className={`chip ${f.lastStatus === "success" ? "bg-green-soft text-green-ink" : f.lastStatus === "failed" ? "bg-rose-soft text-rose" : "bg-slate-soft text-muted"}`}>
                    {f.lastStatus}
                  </span>
                </div>
                {f.lastOutput && <div className="mt-0.5 text-xs text-muted">{f.lastOutput}</div>}
              </div>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={async () => {
                    const res = await api<{ ok: boolean; output: string }>(`/flows/${f.id}/run`, { method: "POST" });
                    setMsg({ tone: res.ok ? "ok" : "error", text: res.output });
                    await load();
                  }}
                >
                  Run now
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose!"
                  onClick={async () => {
                    await api(`/flows/${f.id}`, { method: "DELETE" });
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
  );
}

// ---------------------------------------------------------------------------
// 2. Feather Mesh Multi-Server Pairing Panel
// ---------------------------------------------------------------------------

interface MeshPeer {
  id: number;
  name: string;
  address: string;
  fingerprint: string;
  role: string;
  status: string;
  lastSeenAt: number | null;
  lastVersion: string | null;
}

export function MeshPanel() {
  const [selfNode, setSelfNode] = useState<{ hostname: string; fingerprint: string; version: string } | null>(null);
  const [peers, setPeers] = useState<MeshPeer[]>([]);
  const [pairing, setPairing] = useState<{ hostname: string; fingerprint: string; pairingToken: string; port: number } | null>(null);
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [fingerprint, setFingerprint] = useState("");
  const [role, setRole] = useState("peer");
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await api<{ selfNode: { hostname: string; fingerprint: string; version: string }; peers: MeshPeer[] }>("/mesh/peers");
      setSelfNode(res.selfNode);
      setPeers(res.peers);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const addPeer = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      await api("/mesh/peers", {
        method: "POST",
        body: { name: name.trim(), address: address.trim(), fingerprint: fingerprint.trim(), role },
      });
      setName("");
      setAddress("");
      setFingerprint("");
      setMsg({ tone: "ok", text: "Mesh peer paired." });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  return (
    <section className="card flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Feather Mesh</h2>
            <HelpButton topic="mesh" size="sm" />
          </div>
          <p className="text-xs text-muted">Pair multiple Feather OS servers for fleet monitoring and remote backup targets</p>
        </div>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={async () => {
            const p = await api<{ hostname: string; fingerprint: string; pairingToken: string; port: number }>("/mesh/pairing-token", { method: "POST" });
            setPairing(p);
          }}
        >
          Generate pairing token
        </button>
      </div>

      {selfNode && (
        <div className="rounded-2xl border border-line-soft bg-subtle/60 p-3.5 text-xs text-body">
          This node: <strong>{selfNode.hostname}</strong> · v{selfNode.version} · Fingerprint{" "}
          <code className="font-mono font-semibold text-ink">{selfNode.fingerprint}</code>
        </div>
      )}

      {pairing && (
        <Notice tone="info">
          Pairing token for <strong>{pairing.hostname}</strong> (port {pairing.port}):{" "}
          <code className="font-mono break-all">{pairing.pairingToken}</code> · Fingerprint{" "}
          <code className="font-mono">{pairing.fingerprint}</code>
        </Notice>
      )}
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}

      <form onSubmit={(e) => void addPeer(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-2">
        <label className="field">
          Peer name
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="nas-offsite" required />
        </label>
        <label className="field">
          Peer URL
          <input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="http://10.0.0.20:8080" required spellCheck={false} />
        </label>
        <label className="field">
          Peer fingerprint
          <input value={fingerprint} onChange={(e) => setFingerprint(e.target.value)} placeholder="24-char hex fingerprint" required spellCheck={false} />
        </label>
        <label className="field">
          Role
          <select value={role} onChange={(e) => setRole(e.target.value)}>
            <option value="peer">General peer</option>
            <option value="backup_target">Backup target</option>
            <option value="replica">Replica</option>
          </select>
        </label>
        <div className="flex justify-end sm:col-span-2">
          <button type="submit" className="btn btn-sm">Pair server</button>
        </div>
      </form>

      {peers.length > 0 && (
        <div className="flex flex-col divide-y divide-line-soft">
          {peers.map((p) => (
            <div key={p.id} className="flex flex-wrap items-center justify-between gap-3 py-3 text-sm">
              <div>
                <div className="flex items-center gap-2">
                  <span className="font-semibold text-ink">{p.name}</span>
                  <span className={`chip ${p.status === "online" ? "bg-green-soft text-green-ink" : p.status === "unreachable" ? "bg-rose-soft text-rose" : "bg-slate-soft text-body"}`}>
                    {p.status}
                  </span>
                  <span className="chip bg-slate-soft text-body">{p.role}</span>
                </div>
                <div className="mt-0.5 font-mono text-xs text-muted">
                  {p.address} · fp {p.fingerprint}
                  {p.lastVersion ? ` · v${p.lastVersion}` : ""}
                </div>
              </div>
              <div className="flex gap-1.5">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={async () => {
                    const r = await api<{ online: boolean; version?: string; error?: string }>(`/mesh/peers/${p.id}/ping`, { method: "POST" });
                    setMsg({ tone: r.online ? "ok" : "error", text: r.online ? `${p.name} online (v${r.version ?? "?"})` : `${p.name}: ${r.error}` });
                    await load();
                  }}
                >
                  Ping
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose!"
                  onClick={async () => {
                    await api(`/mesh/peers/${p.id}`, { method: "DELETE" });
                    await load();
                  }}
                >
                  Unpair
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------
// 3. Feather Blueprints Panel
// ---------------------------------------------------------------------------

interface BlueprintSummary {
  id: number;
  name: string;
  description: string | null;
  createdBy: string | null;
  createdAt: number;
}

export function BlueprintsPanel() {
  const [live, setLive] = useState<unknown>(null);
  const [list, setList] = useState<BlueprintSummary[]>([]);
  const [name, setName] = useState("");
  const [desc, setDesc] = useState("");
  const [diffResult, setDiffResult] = useState<{ blueprintName: string; inSync: boolean; changes: { section: string; change: string; item: string }[] } | null>(null);
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await api<{ live: unknown; blueprints: BlueprintSummary[] }>("/blueprints");
      setLive(res.live);
      setList(res.blueprints);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setMsg(null);
    try {
      await api("/blueprints", { method: "POST", body: { name: name.trim(), description: desc.trim() || null } });
      setName("");
      setDesc("");
      setMsg({ tone: "ok", text: "Declarative Blueprint snapshot saved." });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };

  return (
    <section className="card flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Feather Blueprints</h2>
            <HelpButton topic="blueprints" size="sm" />
          </div>
          <p className="text-xs text-muted">Versioned declarative snapshots of stacks, shares, proxy routes, backups, flows, and VMs</p>
        </div>
        {live != null && (
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => {
              const blob = new Blob([JSON.stringify(live, null, 2)], { type: "application/json" });
              const u = URL.createObjectURL(blob);
              const a = document.createElement("a");
              a.href = u;
              a.download = "feather-blueprint.json";
              a.click();
              URL.revokeObjectURL(u);
            }}
          >
            Download live JSON
          </button>
        )}
      </div>

      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}

      <form onSubmit={(e) => void save(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-2">
        <label className="field">
          Snapshot name
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Pre-upgrade baseline" required />
        </label>
        <label className="field">
          Notes (optional)
          <input value={desc} onChange={(e) => setDesc(e.target.value)} placeholder="Known-good production config" />
        </label>
        <div className="flex justify-end sm:col-span-2">
          <button type="submit" className="btn btn-sm">Capture Blueprint</button>
        </div>
      </form>

      {diffResult && (
        <div className="rounded-2xl border border-line bg-subtle/60 p-3.5 text-sm">
          <div className="flex items-center justify-between">
            <span className="font-semibold text-ink">Diff vs “{diffResult.blueprintName}”</span>
            <span className={`chip ${diffResult.inSync ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"}`}>
              {diffResult.inSync ? "In sync" : `${diffResult.changes.length} drift item(s)`}
            </span>
          </div>
          {diffResult.changes.length > 0 && (
            <ul className="mt-2 flex flex-col gap-1 font-mono text-xs text-body">
              {diffResult.changes.map((c, i) => (
                <li key={i}>
                  [{c.section}] {c.change}: {c.item}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}

      {list.length > 0 && (
        <div className="flex flex-col divide-y divide-line-soft">
          {list.map((bp) => (
            <div key={bp.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
              <div>
                <div className="font-semibold text-ink">{bp.name}</div>
                <div className="text-xs text-muted">
                  {bp.description ? `${bp.description} · ` : ""}
                  {bp.createdBy ?? "system"} · {new Date(bp.createdAt * 1000).toLocaleString()}
                </div>
              </div>
              <div className="flex gap-1.5">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={async () => {
                    const d = await api<{ blueprintName: string; inSync: boolean; changes: { section: string; change: string; item: string }[] }>(`/blueprints/${bp.id}/diff`);
                    setDiffResult(d);
                  }}
                >
                  Diff vs live
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose!"
                  onClick={async () => {
                    await api(`/blueprints/${bp.id}`, { method: "DELETE" });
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
  );
}

// ---------------------------------------------------------------------------
// 4. Migration Center Panel (CasaOS / ZimaOS Dry-Run Import)
// ---------------------------------------------------------------------------

interface MigrationPlan {
  platform: string;
  sourceRoot: string;
  dryRun: boolean;
  readyCount: number;
  manualCount: number;
  warnings: string[];
  shares?: [string, string, boolean][];
  apps: { name: string; composePath: string; compatibility: string; notes: string[] }[];
}

export function MigrationPanel() {
  const [platform, setPlatform] = useState("casaos");
  const [sourcePath, setSourcePath] = useState("/DATA");
  const [plan, setPlan] = useState<MigrationPlan | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);

  const scan = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setMsg(null);
    setPlan(null);
    try {
      const res = await api<MigrationPlan>("/migration/scan", {
        method: "POST",
        body: { platform, sourcePath: sourcePath.trim() },
      });
      setPlan(res);
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };

  const applyImport = async () => {
    if (!plan) return;
    setBusy(true);
    setMsg(null);
    try {
      const compatibleNames = plan.apps.filter((a) => a.compatibility !== "manual").map((a) => a.name);
      const res = await api<{ imported: string[]; skipped: { name: string; reason: string }[]; sharesAdded?: string[] }>("/migration/apply", {
        method: "POST",
        body: { platform: plan.platform, sourcePath: plan.sourceRoot, appNames: compatibleNames, includeShares: true },
      });
      setMsg({
        tone: "ok",
        text: `Imported ${res.imported.length} app(s)${res.sharesAdded?.length ? ` and ${res.sharesAdded.length} share(s)` : ""} into Feather OS (${res.skipped.length} skipped). Review them in Apps before starting.`,
      });
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card flex flex-col gap-4">
      <div>
        <div className="flex items-center gap-2">
          <h2 className="font-display text-base font-bold">Migration Center (Dry Import)</h2>
          <HelpButton topic="migration" size="sm" />
        </div>
        <p className="text-xs text-muted">Scan a CasaOS, ZimaOS, or Docker Compose folder read-only to preview compatibility before importing anything</p>
      </div>

      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}

      <form onSubmit={(e) => void scan(e)} className="grid grid-cols-1 gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4 sm:grid-cols-3">
        <label className="field">
          Source platform
          <select value={platform} onChange={(e) => setPlatform(e.target.value)}>
            <option value="bundle">Feather export bundle (any system)</option>
            <option value="casaos">CasaOS</option>
            <option value="zimaos">ZimaOS</option>
            <option value="umbrel">Umbrel</option>
            <option value="truenas">TrueNAS SCALE</option>
            <option value="portainer">Portainer stacks</option>
            <option value="dockge">Dockge</option>
            <option value="compose">Generic Docker Compose</option>
          </select>
        </label>
        <label className="field sm:col-span-2">
          Source directory (read-only scan)
          <input value={sourcePath} onChange={(e) => setSourcePath(e.target.value)} placeholder="/DATA or /mnt/old-server" required spellCheck={false} />
        </label>
        <div className="flex justify-end sm:col-span-3">
          <button type="submit" className="btn btn-sm" disabled={busy} aria-busy={busy}>
            {busy ? "Scanning…" : "Run read-only dry scan"}
          </button>
        </div>
      </form>

      {plan && (
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="chip bg-green-soft text-green-ink">{plan.readyCount} ready</span>
              <span className="chip bg-amber-soft text-amber-ink">{plan.manualCount} needs port remap</span>
              <span className="text-xs text-muted">Dry-run only — source untouched</span>
            </div>
            {plan.readyCount > 0 && (
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void applyImport()}>
                Import {plan.readyCount} ready stack(s)
              </button>
            )}
          </div>
          {plan.shares && plan.shares.length > 0 && (
            <p className="text-xs text-muted">
              Shares that will be recreated: {plan.shares.map(([n, p]) => `${n} (${p})`).join(", ")}
            </p>
          )}
          {plan.warnings.map((w, i) => (
            <Notice key={i} tone="warn">{w}</Notice>
          ))}
          {plan.apps.length > 0 && (
            <div className="flex flex-col divide-y divide-line-soft rounded-2xl border border-line-soft px-3.5">
              {plan.apps.map((app) => (
                <div key={app.name} className="py-3 text-sm">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-ink">{app.name}</span>
                    <span
                      className={`chip ${
                        app.compatibility === "compatible"
                          ? "bg-green-soft text-green-ink"
                          : app.compatibility === "partial"
                            ? "bg-amber-soft text-amber-ink"
                            : "bg-rose-soft text-rose"
                      }`}
                    >
                      {app.compatibility}
                    </span>
                  </div>
                  <div className="mt-0.5 truncate font-mono text-xs text-muted">{app.composePath}</div>
                  {app.notes.map((n, j) => (
                    <div key={j} className="mt-1 text-xs text-body">• {n}</div>
                  ))}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

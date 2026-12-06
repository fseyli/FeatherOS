import { useRouteParam } from "../lib/router";
import { KpiCard } from "../components/widgets/StatCards";
import { VolumeForecasts } from "./ServerReports";
import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { Icon } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { ConfirmDialog, EmptyState, Modal, Notice, type ConfirmRequest } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { formatBytes } from "../lib/format";
import { filesHref } from "../lib/router";
import type { Dataset, Disk, Pool, Share, SharesOverview, SnapshotSchedule, StorageOverview, Vdev, ZfsSnapshot } from "../lib/types";
import { useAuth } from "../store/auth";
import { useTelemetry } from "../store/telemetry";
import { dataDisks } from "../components/widgets/SystemWidgets";
import { PoolLifecycleModal, VolumesAdaptersTab } from "./storage/AdvancedStoragePanels";

type Tab = "overview" | "snapshots" | "shares" | "adapters";

const HEALTH_STYLE: Record<string, string> = {
  good: "bg-green-soft text-green-ink",
  warning: "bg-amber-soft text-amber-ink",
  failing: "bg-rose-soft text-rose",
  standby: "bg-blue-soft text-blue",
  unknown: "bg-slate-soft text-body",
};

function poolTone(state: string): string {
  if (state === "ONLINE") return "bg-green-soft text-green-ink";
  if (state === "DEGRADED") return "bg-amber-soft text-amber-ink";
  return "bg-rose-soft text-rose";
}

function stateDot(state: string): string {
  if (state === "ONLINE") return "bg-green";
  if (state === "DEGRADED") return "bg-amber";
  if (state === "" || state === "AVAIL" || state === "INUSE") return "bg-blue";
  return "bg-rose";
}

function leafName(name: string): string {
  return name.split("/").pop()?.replace(/-part\d+$/, "") ?? name;
}

function timeAgo(seconds: number | null): string {
  if (!seconds) return "never";
  const diff = Date.now() / 1000 - seconds;
  if (diff < 90) return "just now";
  if (diff < 3600) return `${Math.round(diff / 60)} min ago`;
  if (diff < 86400) return `${Math.round(diff / 3600)} h ago`;
  return `${Math.round(diff / 86400)} days ago`;
}

// ---------------------------------------------------------------------------
// Pools and disks
// ---------------------------------------------------------------------------

function VdevGroup({ vdev }: { vdev: Vdev }) {
  const leaves = vdev.children.length ? vdev.children : [vdev];
  const label = vdev.children.length ? vdev.name.replace(/-\d+$/, "") : "disk";
  return (
    <div className="rounded-2xl border border-line-soft bg-subtle p-3">
      <div className="mb-2 flex items-center justify-between text-xs">
        <span className="font-semibold text-body uppercase">{label}</span>
        <span className="text-muted">{vdev.state}</span>
      </div>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(120px,1fr))] gap-2">
        {leaves.map((leaf) => {
          const errors = leaf.readErrors + leaf.writeErrors + leaf.checksumErrors;
          return (
            <div key={leaf.name} title={leaf.name} className="rounded-xl border border-line bg-surface px-3 py-2.5 transition-transform duration-300 ease-(--ease-feather) hover:-translate-y-0.5">
              <div className="flex items-center justify-between gap-2">
                <span className={`size-1.5 rounded-full ${stateDot(leaf.state)}`} />
                {errors > 0 && <span className="chip h-5! bg-rose-soft px-1.5! text-[11px]! text-rose">{errors} errors</span>}
              </div>
              <div className="mt-2 h-6 rounded-md bg-[repeating-linear-gradient(90deg,#E3E4DF_0_3px,transparent_3px_9px)]" aria-hidden="true" />
              <div className="mt-2 truncate text-xs font-semibold">{leafName(leaf.name)}</div>
              <div className="truncate text-[11px] text-muted">{leaf.note ?? leaf.state}</div>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function PoolCard({
  pool,
  isAdmin,
  onScrub,
  onReplace,
  onExpand,
  onExport,
  onDestroy,
}: {
  pool: Pool;
  isAdmin: boolean;
  onScrub: (stop: boolean) => void;
  onReplace: () => void;
  onExpand: () => void;
  onExport: () => void;
  onDestroy: () => void;
}) {
  const root = pool.status?.vdevs.find((v) => v.name === pool.name);
  const groups = root ? (root.children.length ? root.children : [root]) : [];
  const extras = pool.status?.vdevs.filter((v) => v.name !== pool.name) ?? [];
  const layout = groups[0]?.children.length ? groups[0].name.replace(/-\d+$/, "") : groups.length > 1 ? "stripe" : "single disk";
  return (
    <section className="card flex animate-enter flex-col gap-4 [animation-delay:.14s]">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <h2 className="font-display text-lg font-bold">{pool.name}</h2>
          <span className={`chip ${poolTone(pool.health)}`}>{pool.health === "ONLINE" ? <span className="live-dot" /> : null}{pool.health}</span>
          <span className="chip bg-slate-soft text-body">{layout}</span>
          {pool.scrubbing && <span className="chip bg-blue-soft text-blue">Scrubbing</span>}
        </div>
        <div className="flex flex-wrap gap-1.5">
          {pool.mountpoint && (
            <a className="btn btn-secondary btn-sm" href={filesHref(pool.mountpoint.replace(/^\/DATA/, ""))}>
              <Icon name="files" size={15} /> Browse
            </a>
          )}
          {isAdmin && (
            <>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => onScrub(pool.scrubbing)}>
                <Icon name="shield" size={15} /> {pool.scrubbing ? "Stop scrub" : "Scrub"}
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={onReplace}>
                Replace
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={onExpand}>
                Expand
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={onExport}>
                Export
              </button>
              <button type="button" className="icon-btn size-9! text-rose hover:bg-rose-soft!" aria-label={`Destroy ${pool.name}`} onClick={onDestroy}>
                <Icon name="trash" size={17} />
              </button>
            </>
          )}
        </div>
      </div>

      <div>
        <div className="flex items-baseline justify-between text-sm">
          <span className="font-semibold">
            {formatBytes(pool.allocated, 2)} <span className="font-normal text-muted">used of {formatBytes(pool.size)}</span>
          </span>
          <span className="text-xs text-muted">
            {formatBytes(pool.free)} free{pool.fragmentation != null ? ` · ${pool.fragmentation}% fragmented` : ""}
          </span>
        </div>
        <div className="mt-2 h-3 overflow-hidden rounded-full bg-slate-soft">
          <div
            className={`h-full rounded-full transition-[width] duration-700 ease-(--ease-feather) ${pool.capacity >= 90 ? "bg-rose" : pool.capacity >= 80 ? "bg-amber" : "bg-violet"}`}
            style={{ width: `${pool.capacity}%` }}
          />
        </div>
      </div>

      {pool.status?.status && <Notice tone={pool.health === "ONLINE" ? "info" : "warn"}>{pool.status.status} {pool.status.action}</Notice>}

      <div className="flex flex-col gap-2.5">
        {groups.map((g) => (
          <VdevGroup key={g.name} vdev={g} />
        ))}
        {extras.map((g) => (
          <VdevGroup key={g.name} vdev={g} />
        ))}
      </div>
      {pool.status?.scan && <p className="text-xs text-muted">Last scan: {pool.status.scan}</p>}
    </section>
  );
}

/** Drive-bay graphic: one solid block per detected disk, hatched empty bays up to six. */
function DiskBay({ filled }: { filled: number }) {
  const bays = Math.max(6, Math.min(filled, 12));
  return (
    <div className="grid w-fit grid-cols-3 gap-2.5" aria-hidden="true">
      {Array.from({ length: bays }, (_, i) => (
        <span
          key={i}
          className={`h-[62px] w-[104px] animate-enter rounded-[14px] ${i < filled ? (i === 0 ? "bg-panel" : "bg-panel-3") : "hatch ring-1 ring-line ring-inset"}`}
          style={{ animationDelay: `${0.2 + i * 0.04}s` }}
        />
      ))}
    </div>
  );
}

/** Black card listing mounted volumes with usage bars (live telemetry). */
function VolumesCard() {
  const snapshot = useTelemetry((t) => t.snapshot);
  const vols = snapshot ? dataDisks(snapshot.disks) : [];
  const devices = [...new Set(vols.map((v) => `${v.name} · ${v.fileSystem}`))];
  return (
    <section className="flex animate-enter flex-col gap-4 rounded-[28px] bg-panel p-7 text-white [animation-delay:.2s]">
      <h2 className="text-[20px] font-semibold">Volumes</h2>
      {vols.length === 0 && <p className="text-[13.5px] text-on-panel-muted">{snapshot ? "No mounted volumes reported." : "Reading volumes…"}</p>}
      <div className="flex flex-col gap-4">
        {vols.slice(0, 6).map((v) => {
          const pct = v.total ? Math.round(((v.total - v.available) / v.total) * 100) : 0;
          return (
            <div key={v.mountPoint}>
              <div className="flex items-baseline justify-between gap-3 text-[13.5px]">
                <span className="truncate font-mono">{v.mountPoint}</span>
                <span className="flex-none text-on-panel-muted">
                  {pct}% · {formatBytes(v.available)} free
                </span>
              </div>
              <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-white/12">
                <div className={`bar-grow h-full rounded-full ${pct >= 90 ? "bg-rose" : pct >= 80 ? "bg-amber" : "bg-white"}`} style={{ width: `${Math.max(2, pct)}%` }} />
              </div>
            </div>
          );
        })}
      </div>
      {devices.length === 1 && (
        <p className="mt-auto pt-2 text-[13px] text-on-panel-muted">
          All volumes live on <span className="font-mono">{devices[0]}</span>
        </p>
      )}
    </section>
  );
}

function DiskTable({ disks }: { disks: Disk[] }) {
  return (
    <section className="card animate-enter p-3! [animation-delay:.2s] sm:p-4!">
      <div className="flex items-center justify-between px-3 pt-2 pb-2">
        <h2 className="text-[17px] font-semibold">Disks</h2>
        <span className="text-[13px] text-muted">SMART checked automatically</span>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full min-w-[860px] text-[13px]">
          <thead>
            <tr className="text-left text-xs text-muted">
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Disk</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Size</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Used by</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Temp</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Powered on</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Wear</th>
              <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Health</th>
            </tr>
          </thead>
          <tbody>
            {disks.map((d) => {
              const s = d.smart;
              return (
                <tr key={d.path} className="border-t border-line text-body first:border-t-0">
                  <td className="px-3 py-3">
                    <div className="flex items-center gap-3">
                      <span className={`flex size-10 flex-none items-center justify-center rounded-[12px] ${d.kind === "hdd" ? "bg-sand text-sand-ink" : "bg-sky text-sky-ink"}`}>
                        <Icon name="server" size={18} />
                      </span>
                      <div className="min-w-0">
                        <div className="truncate font-semibold text-ink">{d.model ?? d.name}</div>
                        <div className="font-mono text-[12px] text-muted">
                          {d.path} · {d.kind.toUpperCase()}
                          {s?.rotationRpm ? ` · ${s.rotationRpm} rpm` : ""}
                        </div>
                      </div>
                    </div>
                  </td>
                  <td className="px-3 py-3">{formatBytes(d.size)}</td>
                  <td className="px-3 py-3">
                    <span
                      className={`chip ${
                        d.usage === "free" ? "bg-green-soft text-green-ink" : d.usage === "system" ? "bg-blue-soft text-blue" : d.usage === "zfs" ? "bg-violet-soft text-violet" : "bg-slate-soft text-body"
                      }`}
                    >
                      {d.usage === "zfs" ? `Pool ${d.pool ?? ""}` : d.usage === "free" ? "Unused" : d.usage === "formatted" ? "Has data" : d.usage === "system" ? "System" : "Mounted"}
                    </span>
                  </td>
                  <td className={`px-3 py-3 ${s?.temperature != null && s.temperature >= 50 ? "font-semibold text-amber-ink" : ""}`}>{s?.temperature != null ? `${s.temperature}°C` : "—"}</td>
                  <td className="px-3 py-3">{s?.powerOnHours != null ? `${(s.powerOnHours / 8766).toFixed(1)} years` : "—"}</td>
                  <td className="px-3 py-3">
                    {s?.wearPercent != null ? (
                      <div className="flex items-center gap-2">
                        <div className="h-1.5 w-16 overflow-hidden rounded-full bg-slate-soft">
                          <div className={`h-full rounded-full ${s.wearPercent >= 80 ? "bg-rose" : "bg-teal"}`} style={{ width: `${Math.max(3, s.wearPercent)}%` }} />
                        </div>
                        {s.wearPercent}%
                      </div>
                    ) : (
                      "—"
                    )}
                  </td>
                  <td className="px-3 py-3">
                    <span className={`chip ${HEALTH_STYLE[s?.health ?? "unknown"]}`} title={s?.messages.join("\n") || undefined}>
                      <span className="size-1.5 rounded-full bg-current" />
                      {s ? { good: "Healthy", warning: "Check", failing: "Failing", standby: "Asleep", unknown: "Unknown" }[s.health] : "No SMART"}
                    </span>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function CreatePoolModal({ open, disks, onClose, onCreated }: { open: boolean; disks: Disk[]; onClose: () => void; onCreated: () => void }) {
  const candidates = disks.filter((d) => d.usage === "free" || d.usage === "formatted");
  const [name, setName] = useState("tank");
  const [selected, setSelected] = useState<string[]>([]);
  const [layout, setLayout] = useState("mirror");
  const [compression, setCompression] = useState("zstd");
  const [wipe, setWipe] = useState(false);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setSelected([]);
      setWipe(false);
      setTyped("");
      setError(null);
    }
  }, [open]);

  const layouts = [
    { id: "stripe", label: "Stripe", min: 1, note: "All space, no protection" },
    { id: "mirror", label: "Mirror", min: 2, note: "Survives all but one disk failing" },
    { id: "raidz1", label: "RAID-Z1", min: 3, note: "Survives 1 disk failing" },
    { id: "raidz2", label: "RAID-Z2", min: 4, note: "Survives 2 disks failing" },
    { id: "raidz3", label: "RAID-Z3", min: 5, note: "Survives 3 disks failing" },
  ];
  const chosen = candidates.filter((d) => selected.includes(d.byId ?? d.path));
  const smallest = chosen.length ? Math.min(...chosen.map((d) => d.size)) : 0;
  const parity = { stripe: 0, mirror: chosen.length - 1, raidz1: 1, raidz2: 2, raidz3: 3 }[layout] ?? 0;
  const usable = layout === "mirror" ? smallest : Math.max(0, chosen.length - parity) * smallest;
  const current = layouts.find((l) => l.id === layout)!;
  const valid = chosen.length >= current.min && wipe && typed === name && name.length > 0;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api("/storage/pools", { body: { name, layout, disks: selected, compression, wipe } });
      onCreated();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={760}
      title="Create storage pool"
      subtitle="ZFS checksums every block and repairs damage from the redundant copies."
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" form="pool-form" className="btn bg-rose!" disabled={!valid || busy}>
            {busy ? "Creating…" : "Erase disks and create"}
          </button>
        </>
      }
    >
      {candidates.length === 0 ? (
        <EmptyState icon="storage" title="No unused disks">
          Connect a new disk. Disks already holding the system, a pool or mounted data are not offered.
        </EmptyState>
      ) : (
        <form id="pool-form" onSubmit={submit} className="flex flex-col gap-5">
          <div>
            <div className="mb-2 text-[13px] font-medium">Disks</div>
            <div className="grid gap-2 sm:grid-cols-2">
              {candidates.map((d) => {
                const id = d.byId ?? d.path;
                const on = selected.includes(id);
                return (
                  <label key={id} className={`flex cursor-pointer items-center gap-3 rounded-2xl border p-3 transition-colors ${on ? "border-teal bg-teal-soft/50" : "border-line hover:bg-subtle"}`}>
                    <input type="checkbox" className="size-4 accent-teal" checked={on} onChange={() => setSelected((s) => (on ? s.filter((x) => x !== id) : [...s, id]))} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm font-semibold">{d.model ?? d.name}</span>
                      <span className="block text-xs text-muted">
                        {d.path} · {formatBytes(d.size)} · {d.kind.toUpperCase()}
                        {d.usage === "formatted" ? " · has data" : ""}
                      </span>
                    </span>
                  </label>
                );
              })}
            </div>
          </div>

          <div>
            <div className="mb-2 text-[13px] font-medium">Layout</div>
            <div className="grid gap-2 sm:grid-cols-5">
              {layouts.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  disabled={chosen.length < l.min}
                  onClick={() => setLayout(l.id)}
                  className={`rounded-2xl border p-3 text-left transition-colors disabled:opacity-40 ${layout === l.id ? "border-ink bg-ink text-white" : "border-line hover:bg-subtle"}`}
                >
                  <span className="block text-sm font-semibold">{l.label}</span>
                  <span className={`block text-[11px] ${layout === l.id ? "text-[#C4C7CD]" : "text-muted"}`}>{l.note}</span>
                </button>
              ))}
            </div>
            <p className="mt-2 text-xs text-muted">
              {chosen.length < current.min ? `${current.label} needs at least ${current.min} disks.` : `About ${formatBytes(usable)} usable from ${chosen.length} disk${chosen.length === 1 ? "" : "s"}.`}
            </p>
          </div>

          <div className="grid gap-4 sm:grid-cols-2">
            <label className="field">
              Pool name
              <input required pattern="[A-Za-z][A-Za-z0-9_.\-]{0,62}" value={name} onChange={(e) => setName(e.target.value)} />
              <span className="text-xs font-normal text-muted">Mounted at /DATA/{name || "…"}</span>
            </label>
            <label className="field">
              Compression
              <select value={compression} onChange={(e) => setCompression(e.target.value)} className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px]">
                <option value="zstd">zstd (recommended)</option>
                <option value="lz4">lz4 (fastest)</option>
                <option value="off">Off</option>
              </select>
            </label>
          </div>

          <div className="flex flex-col gap-3 rounded-2xl bg-rose-soft p-4 text-[13px] text-rose">
            <label className="flex items-start gap-2.5">
              <input type="checkbox" className="mt-0.5 size-4 accent-rose" checked={wipe} onChange={(e) => setWipe(e.target.checked)} />
              Everything on the selected disks will be permanently erased.
            </label>
            <label className="field text-rose">
              Type the pool name to confirm
              <input value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" spellCheck={false} />
            </label>
          </div>
          {error && <Notice tone="error">{error}</Notice>}
        </form>
      )}
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Datasets and snapshots
// ---------------------------------------------------------------------------

function DatasetModal({ dataset, pools, onClose, onSaved }: { dataset: Dataset | "new" | null; pools: Pool[]; onClose: () => void; onSaved: () => void }) {
  const isNew = dataset === "new";
  const [name, setName] = useState("");
  const [compression, setCompression] = useState("inherit");
  const [quotaGb, setQuotaGb] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
    if (dataset === "new") {
      setName(`${pools[0]?.name ?? "tank"}/`);
      setCompression("inherit");
      setQuotaGb("");
    } else if (dataset) {
      setName(dataset.name);
      setCompression(dataset.compression);
      setQuotaGb(dataset.quota ? String(Math.round(dataset.quota / 1024 ** 3)) : "");
    }
  }, [dataset, pools]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const quota = quotaGb ? Math.round(Number(quotaGb) * 1024 ** 3) : 0;
    try {
      await api("/storage/datasets", {
        method: isNew ? "POST" : "PATCH",
        body: { name, compression: compression === "inherit" ? undefined : compression, quota: isNew ? quota || undefined : quota },
      });
      onSaved();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <Modal
      open={dataset !== null}
      onClose={onClose}
      width={520}
      title={isNew ? "New dataset" : `Edit ${typeof dataset === "object" && dataset ? dataset.name : ""}`}
      subtitle="Datasets are folders with their own compression, quota and snapshots."
      footer={
        <button type="submit" form="dataset-form" className="btn">
          {isNew ? "Create" : "Save"}
        </button>
      }
    >
      <form id="dataset-form" onSubmit={submit} className="flex flex-col gap-4">
        <label className="field">
          Name
          <input required readOnly={!isNew} value={name} onChange={(e) => setName(e.target.value)} placeholder="tank/media" />
        </label>
        <div className="grid gap-4 sm:grid-cols-2">
          <label className="field">
            Compression
            <select value={compression} onChange={(e) => setCompression(e.target.value)} className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px]">
              {isNew && <option value="inherit">Same as parent</option>}
              <option value="zstd">zstd</option>
              <option value="lz4">lz4</option>
              <option value="off">off</option>
            </select>
          </label>
          <label className="field">
            Quota (GB)
            <input type="number" min={0} value={quotaGb} onChange={(e) => setQuotaGb(e.target.value)} placeholder="No limit" />
          </label>
        </div>
        {error && <Notice tone="error">{error}</Notice>}
      </form>
    </Modal>
  );
}

function SnapshotsTab({
  overview,
  schedules,
  isAdmin,
  reload,
  confirm,
}: {
  overview: StorageOverview;
  schedules: SnapshotSchedule[];
  isAdmin: boolean;
  reload: () => void;
  confirm: (c: ConfirmRequest) => void;
}) {
  const [editing, setEditing] = useState<Dataset | "new" | null>(null);
  const [filter, setFilter] = useState<string>("all");
  const [error, setError] = useState<string | null>(null);
  const filesystems = overview.datasets.filter((d) => d.kind === "filesystem");
  const snapshots = useMemo(
    () => overview.snapshots.filter((s) => filter === "all" || s.dataset === filter).slice().reverse(),
    [overview.snapshots, filter],
  );

  const act = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
      reload();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const schedule = (dataset: string, frequency: SnapshotSchedule["frequency"]) => schedules.find((s) => s.dataset === dataset && s.frequency === frequency);
  const KEEP = { hourly: 24, daily: 14, weekly: 8 } as const;

  if (!overview.zfsAvailable || overview.pools.length === 0) {
    return <EmptyState icon="layers" title="No ZFS pools yet">Create a pool on the Overview tab to use datasets and snapshots.</EmptyState>;
  }

  const rollback = (snap: ZfsSnapshot) =>
    confirm({
      title: `Roll back ${snap.dataset}?`,
      body: `Everything in ${snap.dataset} returns to how it was on ${new Date(snap.created * 1000).toLocaleString()}. Changes made since then are lost.`,
      confirmLabel: "Roll back",
      danger: true,
      option: "Also delete snapshots taken after this one (required if any exist)",
      run: (destroyNewer) => api("/storage/snapshots/rollback", { body: { name: snap.name, destroyNewer } }).then(reload),
    });

  return (
    <div className="flex flex-col gap-5">
      {error && <Notice tone="error">{error}</Notice>}
      <section className="card animate-enter p-2! [animation-delay:.12s]">
        <div className="flex items-center justify-between px-3 pt-3 pb-1">
          <h2 className="font-display text-base font-bold">Datasets</h2>
          {isAdmin && (
            <button type="button" className="btn btn-sm" onClick={() => setEditing("new")}>
              <Icon name="plus" size={15} /> New dataset
            </button>
          )}
        </div>
        <div className="overflow-x-auto">
          <table className="w-full min-w-[900px] text-[13px]">
            <thead>
              <tr className="text-left text-xs text-muted">
                <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Dataset</th>
                <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Used</th>
                <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Compression</th>
                <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Quota</th>
                <th className="border-b border-line px-3 py-2.5 text-[11.5px] font-semibold tracking-[0.05em] uppercase">Automatic snapshots</th>
                <th className="px-3 py-2.5" />
              </tr>
            </thead>
            <tbody>
              {filesystems.map((d) => (
                <tr key={d.name} className="border-t border-line-soft text-body">
                  <td className="px-3 py-3">
                    <div className="font-semibold text-ink">{d.name}</div>
                    <div className="text-xs text-muted">{d.mountpoint ?? "not mounted"}</div>
                  </td>
                  <td className="px-3 py-3">
                    {formatBytes(d.used)} <span className="text-xs text-muted">· {formatBytes(d.available)} free</span>
                  </td>
                  <td className="px-3 py-3">
                    {d.compression} <span className="text-xs text-muted">· {d.compressRatio}×</span>
                  </td>
                  <td className="px-3 py-3">{d.quota ? formatBytes(d.quota) : "—"}</td>
                  <td className="px-3 py-3">
                    <div className="flex flex-wrap gap-1.5">
                      {(["hourly", "daily", "weekly"] as const).map((f) => {
                        const s = schedule(d.name, f);
                        const on = Boolean(s?.enabled);
                        return (
                          <button
                            key={f}
                            type="button"
                            disabled={!isAdmin}
                            title={s ? `Keeps ${s.keep} · last ${timeAgo(s.lastRun)}${s.lastError ? ` · ${s.lastError}` : ""}` : `Keep the last ${KEEP[f]}`}
                            onClick={() => void act(() => api("/storage/schedules", { method: "PUT", body: { dataset: d.name, frequency: f, keep: s?.keep ?? KEEP[f], enabled: !on } }))}
                            className={`chip cursor-pointer transition-colors ${on ? "bg-teal text-white" : "bg-slate-soft text-body hover:bg-line"} ${s?.lastError ? "ring-2 ring-rose/40" : ""}`}
                          >
                            {f}
                          </button>
                        );
                      })}
                    </div>
                  </td>
                  <td className="px-3 py-2">
                    {isAdmin && (
                      <div className="flex justify-end gap-0.5">
                        <button type="button" className="icon-btn size-9!" title="Snapshot now" aria-label={`Snapshot ${d.name} now`} onClick={() => void act(() => api("/storage/snapshots", { body: { dataset: d.name } }))}>
                          <Icon name="clock" size={17} />
                        </button>
                        <button type="button" className="icon-btn size-9!" title="Edit" aria-label={`Edit ${d.name}`} onClick={() => setEditing(d)}>
                          <Icon name="settings" size={17} />
                        </button>
                        {d.name.includes("/") && (
                          <button
                            type="button"
                            className="icon-btn size-9! text-rose hover:bg-rose-soft!"
                            aria-label={`Delete ${d.name}`}
                            onClick={() =>
                              confirm({
                                title: `Delete ${d.name}?`,
                                body: "The dataset, its files and its snapshots are permanently deleted.",
                                confirmLabel: "Delete",
                                danger: true,
                                typed: d.name,
                                option: "Also delete child datasets",
                                run: (recursive) => api(`/storage/datasets?name=${encodeURIComponent(d.name)}&recursive=${recursive}`, { method: "DELETE" }).then(reload),
                              })
                            }
                          >
                            <Icon name="trash" size={17} />
                          </button>
                        )}
                      </div>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section className="card animate-enter p-2! [animation-delay:.16s]">
        <div className="flex flex-wrap items-center justify-between gap-3 px-3 pt-3 pb-1">
          <h2 className="font-display text-base font-bold">Snapshots</h2>
          <select value={filter} onChange={(e) => setFilter(e.target.value)} className="h-9 rounded-xl border border-line bg-surface px-2.5 text-[13px]" aria-label="Filter by dataset">
            <option value="all">All datasets</option>
            {filesystems.map((d) => (
              <option key={d.name} value={d.name}>
                {d.name}
              </option>
            ))}
          </select>
        </div>
        {snapshots.length === 0 ? (
          <p className="px-3 py-6 text-center text-sm text-muted">No snapshots yet. Take one now or turn on a schedule.</p>
        ) : (
          <div className="max-h-[480px] overflow-auto">
            <table className="w-full min-w-[680px] text-[13px]">
              <tbody>
                {snapshots.map((s) => (
                  <tr key={s.name} className="border-t border-line-soft text-body">
                    <td className="px-3 py-2.5">
                      <span className={`chip mr-2 ${s.snapshot.startsWith("feather-") ? "bg-violet-soft text-violet" : "bg-blue-soft text-blue"}`}>{s.snapshot.startsWith("feather-") ? "auto" : "manual"}</span>
                      <span className="font-medium text-ink">{s.dataset}</span>
                      <span className="text-muted">@{s.snapshot}</span>
                    </td>
                    <td className="px-3 py-2.5 text-muted">{new Date(s.created * 1000).toLocaleString()}</td>
                    <td className="px-3 py-2.5">{formatBytes(s.used)}</td>
                    <td className="px-3 py-1.5">
                      {isAdmin && (
                        <div className="flex justify-end gap-1">
                          <button type="button" className="btn btn-secondary btn-sm h-8!" onClick={() => rollback(s)}>
                            Roll back
                          </button>
                          <button
                            type="button"
                            className="icon-btn size-8! text-rose hover:bg-rose-soft!"
                            aria-label={`Delete snapshot ${s.name}`}
                            onClick={() =>
                              confirm({
                                title: "Delete snapshot?",
                                body: `${s.name} will be deleted. This frees ${formatBytes(s.used)}.`,
                                confirmLabel: "Delete",
                                danger: true,
                                run: () => api(`/storage/snapshots?name=${encodeURIComponent(s.name)}`, { method: "DELETE" }).then(reload),
                              })
                            }
                          >
                            <Icon name="trash" size={15} />
                          </button>
                        </div>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <DatasetModal
        dataset={editing}
        pools={overview.pools}
        onClose={() => setEditing(null)}
        onSaved={() => {
          setEditing(null);
          reload();
        }}
      />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Shares
// ---------------------------------------------------------------------------

const EMPTY_SHARE: Share = { id: 0, name: "", path: "/DATA/", comment: "", smb: true, nfs: false, readOnly: false, guest: false, smbUsers: [], nfsClients: "" };

function ShareModal({ share, users, onClose, onSaved }: { share: Share | null; users: string[]; onClose: () => void; onSaved: (warnings: string[]) => void }) {
  const [draft, setDraft] = useState<Share>(EMPTY_SHARE);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setError(null);
    if (share) setDraft(share);
  }, [share]);
  const set = <K extends keyof Share>(key: K, value: Share[K]) => setDraft((d) => ({ ...d, [key]: value }));
  const access = (user: string) => draft.smbUsers.find((u) => u.user === user);
  const setAccess = (user: string, level: "none" | "read" | "write") =>
    set("smbUsers", [...draft.smbUsers.filter((u) => u.user !== user), ...(level === "none" ? [] : [{ user, write: level === "write" }])]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      const res = await api<{ warnings: string[] }>(draft.id ? `/shares/${draft.id}` : "/shares", { method: draft.id ? "PUT" : "POST", body: draft });
      onSaved(res.warnings);
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <Modal
      open={share !== null}
      onClose={onClose}
      width={640}
      title={draft.id ? `Edit ${share?.name}` : "New share"}
      footer={
        <button type="submit" form="share-form" className="btn">
          Save share
        </button>
      }
    >
      <form id="share-form" onSubmit={submit} className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <label className="field">
            Share name
            <input required maxLength={32} value={draft.name} onChange={(e) => set("name", e.target.value)} placeholder="Media" />
          </label>
          <label className="field">
            Folder
            <input required value={draft.path} onChange={(e) => set("path", e.target.value)} placeholder="/DATA/Media" />
          </label>
        </div>
        <label className="field">
          Description (optional)
          <input value={draft.comment} onChange={(e) => set("comment", e.target.value)} />
        </label>
        <div className="flex flex-wrap gap-4 text-[13px]">
          {(
            [
              ["smb", "Windows & Mac (SMB)"],
              ["nfs", "Linux (NFS)"],
              ["readOnly", "Read-only"],
              ["guest", "Allow guests (no password)"],
            ] as const
          ).map(([key, label]) => (
            <label key={key} className="flex items-center gap-2">
              <input type="checkbox" className="size-4 accent-teal" checked={draft[key]} onChange={(e) => set(key, e.target.checked)} />
              {label}
            </label>
          ))}
        </div>
        {draft.smb && !draft.guest && (
          <div>
            <div className="mb-2 text-[13px] font-medium">Who can connect over SMB</div>
            {users.length === 0 ? (
              <Notice tone="info">Add an SMB user below the share list first.</Notice>
            ) : (
              <div className="flex flex-col gap-1.5">
                {users.map((u) => {
                  const a = access(u);
                  const level = a ? (a.write ? "write" : "read") : "none";
                  return (
                    <div key={u} className="flex items-center justify-between gap-3 rounded-xl bg-subtle px-3 py-2">
                      <span className="text-sm font-medium">{u}</span>
                      <div className="seg scale-90">
                        {(["none", "read", "write"] as const).map((l) => (
                          <button key={l} type="button" aria-pressed={level === l} onClick={() => setAccess(u, l)}>
                            {l === "none" ? "No access" : l === "read" ? "Read" : "Read & write"}
                          </button>
                        ))}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
        {draft.nfs && (
          <label className="field">
            NFS clients
            <input value={draft.nfsClients} onChange={(e) => set("nfsClients", e.target.value)} placeholder="192.168.1.0/24" />
            <span className="text-xs font-normal text-muted">Networks or addresses allowed to mount, separated by spaces.</span>
          </label>
        )}
        {error && <Notice tone="error">{error}</Notice>}
      </form>
    </Modal>
  );
}

function SharesTab({ isAdmin, confirm }: { isAdmin: boolean; confirm: (c: ConfirmRequest) => void }) {
  const [data, setData] = useState<SharesOverview | null>(null);
  const [users, setUsers] = useState<string[]>([]);
  const [editing, setEditing] = useState<Share | null>(null);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [newUser, setNewUser] = useState({ username: "", password: "" });

  const load = useCallback(() => {
    api<SharesOverview>("/shares").then(setData).catch((err: unknown) => setError(errorMessage(err)));
    api<string[]>("/shares/users").then(setUsers).catch(() => setUsers([]));
  }, []);
  useEffect(load, [load]);

  const addUser = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      await api("/shares/users", { body: newUser });
      setNewUser({ username: "", password: "" });
      load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <div className="flex flex-col gap-5">
      {data && !data.sambaInstalled && <Notice tone="warn">Samba is not installed, so SMB shares are saved but not active yet.</Notice>}
      {warnings.map((w) => (
        <Notice key={w} tone="warn">
          {w}
        </Notice>
      ))}
      {error && <Notice tone="error">{error}</Notice>}

      <section className="card animate-enter [animation-delay:.12s]">
        <div className="flex items-center justify-between">
          <h2 className="font-display text-base font-bold">Shared folders</h2>
          {isAdmin && (
            <button type="button" className="btn btn-sm" onClick={() => setEditing({ ...EMPTY_SHARE })}>
              <Icon name="plus" size={15} /> New share
            </button>
          )}
        </div>
        {data && data.shares.length === 0 && <p className="py-6 text-center text-sm text-muted">No shares yet. Share a folder so computers on your network can open it.</p>}
        <ul className="mt-2">
          {data?.shares.map((s) => (
            <li key={s.id} className="flex flex-wrap items-center gap-3 border-t border-line-soft py-3 first:border-t-0">
              <span className="flex size-10 flex-none items-center justify-center rounded-xl bg-teal-soft text-teal">
                <Icon name="files" size={19} />
              </span>
              <div className="min-w-[200px] flex-1">
                <div className="flex flex-wrap items-center gap-2 text-sm font-semibold">
                  {s.name}
                  {s.smb && <span className="chip bg-slate-soft text-body">SMB</span>}
                  {s.nfs && <span className="chip bg-slate-soft text-body">NFS</span>}
                  {s.readOnly && <span className="chip bg-blue-soft text-blue">Read-only</span>}
                  {s.guest && <span className="chip bg-amber-soft text-amber-ink">Guests</span>}
                </div>
                <div className="truncate text-xs text-muted">
                  {s.path}
                  {s.smb && !s.guest && s.smbUsers.length > 0 && ` · ${s.smbUsers.map((u) => `${u.user}${u.write ? "" : " (read)"}`).join(", ")}`}
                  {s.nfs && ` · NFS ${s.nfsClients}`}
                </div>
              </div>
              {isAdmin && (
                <div className="flex gap-0.5">
                  <button type="button" className="icon-btn size-9!" aria-label={`Edit ${s.name}`} onClick={() => setEditing(s)}>
                    <Icon name="settings" size={17} />
                  </button>
                  <button
                    type="button"
                    className="icon-btn size-9! text-rose hover:bg-rose-soft!"
                    aria-label={`Remove ${s.name}`}
                    onClick={() =>
                      confirm({
                        title: `Stop sharing ${s.name}?`,
                        body: "Computers can no longer connect to it. The folder and its files are kept.",
                        confirmLabel: "Stop sharing",
                        danger: true,
                        run: () => api(`/shares/${s.id}`, { method: "DELETE" }).then(load),
                      })
                    }
                  >
                    <Icon name="trash" size={17} />
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
      </section>

      <section className="card animate-enter [animation-delay:.16s]">
        <h2 className="font-display text-base font-bold">SMB users</h2>
        <p className="mt-1 text-[13px] text-muted">Accounts used to connect from Windows, macOS and phones. Each gets its own password.</p>
        <div className="mt-3 flex flex-wrap gap-2">
          {users.map((u) => (
            <span key={u} className="chip h-8! gap-2 bg-subtle pr-1! text-body">
              <Icon name="user" size={14} /> {u}
              {isAdmin && (
                <button
                  type="button"
                  aria-label={`Remove ${u}`}
                  className="flex size-6 items-center justify-center rounded-full hover:bg-rose-soft hover:text-rose"
                  onClick={() =>
                    confirm({
                      title: `Remove SMB access for ${u}?`,
                      body: "They can no longer connect to shares. Files they created are kept.",
                      confirmLabel: "Remove",
                      danger: true,
                      run: () => api(`/shares/users/${encodeURIComponent(u)}`, { method: "DELETE" }).then(load),
                    })
                  }
                >
                  <Icon name="close" size={13} />
                </button>
              )}
            </span>
          ))}
          {users.length === 0 && <span className="text-[13px] text-muted">No SMB users yet.</span>}
        </div>
        {isAdmin && (
          <form onSubmit={addUser} className="mt-4 flex flex-wrap items-end gap-3">
            <label className="field min-w-[180px] flex-1">
              User name
              <input required pattern="[a-z_][a-z0-9_\-]{0,31}" value={newUser.username} onChange={(e) => setNewUser((u) => ({ ...u, username: e.target.value.toLowerCase() }))} autoComplete="off" />
            </label>
            <label className="field min-w-[180px] flex-1">
              Password
              <input required type="password" minLength={8} value={newUser.password} onChange={(e) => setNewUser((u) => ({ ...u, password: e.target.value }))} autoComplete="new-password" />
            </label>
            <button type="submit" className="btn">
              Add or reset
            </button>
          </form>
        )}
      </section>

      <ShareModal
        share={editing}
        users={users}
        onClose={() => setEditing(null)}
        onSaved={(w) => {
          setEditing(null);
          setWarnings(w);
          load();
        }}
      />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function Storage() {
  const selectedMount = useRouteParam();
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [tab, setTab] = useState<Tab>("overview");
  const [disks, setDisks] = useState<Disk[] | null>(null);
  const [overview, setOverview] = useState<StorageOverview | null>(null);
  const [schedules, setSchedules] = useState<SnapshotSchedule[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [lifecycle, setLifecycle] = useState<{ mode: "replace" | "expand"; pool: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  const load = useCallback((refreshSmart = false) => {
    setError(null);
    const tasks = [
      api<Disk[]>(`/storage/disks${refreshSmart ? "?refresh=true" : ""}`).then(setDisks),
      api<StorageOverview>("/storage/zfs").then(setOverview),
      api<SnapshotSchedule[]>("/storage/schedules").then(setSchedules),
    ];
    return Promise.allSettled(tasks).then((results) => {
      const failed = results.find((r): r is PromiseRejectedResult => r.status === "rejected");
      if (failed) setError(errorMessage(failed.reason));
    });
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const pools = overview?.pools ?? [];
  const totals = pools.reduce((acc, p) => ({ size: acc.size + p.size, used: acc.used + p.allocated }), { size: 0, used: 0 });
  const healthy = (disks ?? []).filter((d) => d.smart?.health === "good" || d.smart?.health === "standby").length;

  return (
    <>
      {selectedMount && <VolumeForecasts mount={selectedMount} />}
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Storage</h1>
            <HelpButton topic="storage" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">
            {pools.length} pool{pools.length === 1 ? "" : "s"} · {disks?.length ?? 0} disks
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg" role="tablist" aria-label="Storage view">
            {(
              [
                ["overview", "Pools & disks"],
                ["adapters", "Volumes & import"],
                ["snapshots", "Datasets & snapshots"],
                ["shares", "Shares"],
              ] as const
            ).map(([id, label]) => (
              <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>
                {label}
              </button>
            ))}
          </div>
          {tab === "overview" && (
            <>
              <button
                type="button"
                className="btn btn-secondary"
                disabled={refreshing}
                onClick={() => {
                  setRefreshing(true);
                  void load(true).finally(() => setRefreshing(false));
                }}
              >
                <Icon name="restart" size={17} className={refreshing ? "ic-spin" : "ic-spin-hover"} /> {refreshing ? "Reading disks…" : "Refresh"}
              </button>
              {isAdmin && overview?.zfsAvailable && (
                <button type="button" className="btn" onClick={() => setCreating(true)}>
                  <Icon name="plus" size={17} /> Create pool
                </button>
              )}
            </>
          )}
        </div>
      </section>

      {error && (
        <div className="mb-5">
          <Notice tone="warn">{error}</Notice>
        </div>
      )}

      {tab === "overview" && (
        <div className="flex flex-col gap-5">
          <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
            {[
              { label: "Pool capacity", value: formatBytes(totals.size), sub: totals.size ? `${Math.round((totals.used / totals.size) * 100)}% used` : "No pools yet", icon: "storage" as const },
              { label: "Disk health", value: disks ? `${healthy} / ${disks.length}` : "—", sub: disks ? (healthy === disks.length ? "All healthy" : "Check SMART") : "Reading…", icon: "shield" as const },
              { label: "Snapshots", value: String(overview?.snapshots.length ?? 0), sub: "ZFS", icon: "layers" as const },
              { label: "Raw capacity", value: formatBytes((disks ?? []).reduce((sum, d) => sum + d.size, 0)), sub: `${disks?.length ?? 0} disk${disks?.length === 1 ? "" : "s"}`, icon: "storage" as const },
            ].map((k, i) => (
              <KpiCard key={k.label} label={k.label} value={k.value} sub={k.sub} icon={k.icon} index={i} />
            ))}
          </div>

          {overview && !overview.zfsAvailable && <Notice tone="info">ZFS is not installed on this server (zfsutils-linux), so pools cannot be created. Disks are still listed below.</Notice>}
          {overview && pools.length === 0 && (
            <div className="grid gap-4 lg:grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)]">
              <section className="card flex animate-enter flex-col gap-5 p-7! [animation-delay:.16s]">
                <DiskBay filled={disks?.length ?? 0} />
                <div>
                  <h2 className="text-[22px] font-semibold tracking-[-0.02em]">No storage pools yet</h2>
                  <p className="mt-2 max-w-lg text-[14px] leading-relaxed text-muted">
                    Combine disks into a pool that checks and repairs your data, with optional redundancy. Snapshots and shares become available once a pool exists.
                  </p>
                </div>
                {isAdmin && (
                  <div className="flex flex-wrap gap-2.5">
                    <button type="button" className="btn" disabled={!overview.zfsAvailable} onClick={() => setCreating(true)}>
                      <Icon name="plus" size={17} /> Create a pool
                    </button>
                    <button type="button" className="btn btn-secondary" onClick={() => setTab("adapters")}>
                      Import existing pool
                    </button>
                  </div>
                )}
              </section>
              <VolumesCard />
            </div>
          )}
          {pools.map((p) => (
            <PoolCard
              key={p.name}
              pool={p}
              isAdmin={isAdmin}
              onScrub={(stop) => void api(`/storage/pools/${encodeURIComponent(p.name)}/scrub?stop=${stop}`, { method: "POST" }).then(() => load(), (e: unknown) => setError(errorMessage(e)))}
              onReplace={() => setLifecycle({ mode: "replace", pool: p.name })}
              onExpand={() => setLifecycle({ mode: "expand", pool: p.name })}
              onExport={() =>
                setConfirm({
                  title: `Export pool ${p.name}?`,
                  body: `Safely unmounts and detaches ${p.name} so its disks can be moved or re-imported later. Data is preserved.`,
                  confirmLabel: "Export pool",
                  run: () => api(`/storage/pools/${encodeURIComponent(p.name)}/export`, { method: "POST" }).then(() => load()),
                })
              }
              onDestroy={() =>
                setConfirm({
                  title: `Destroy pool ${p.name}?`,
                  body: `Every dataset, file and snapshot in ${p.name} (${formatBytes(p.allocated)}) is permanently erased, and its disks become free.`,
                  confirmLabel: "Destroy pool",
                  typed: p.name,
                  danger: true,
                  run: () => api(`/storage/pools/${encodeURIComponent(p.name)}`, { method: "DELETE", body: { confirm: p.name } }).then(() => load()),
                })
              }
            />
          ))}
          {pools.length > 0 && <VolumesCard />}
          {disks && disks.length > 0 && <DiskTable disks={disks} />}
          {disks === null && !error && <div className="card h-48 animate-pulse" />}
        </div>
      )}

      {tab === "adapters" && <VolumesAdaptersTab disks={disks ?? []} onPoolsChanged={() => void load()} />}
      {tab === "snapshots" && overview && <SnapshotsTab overview={overview} schedules={schedules} isAdmin={isAdmin} reload={() => void load()} confirm={setConfirm} />}
      {tab === "shares" && <SharesTab isAdmin={isAdmin} confirm={setConfirm} />}

      <PoolLifecycleModal
        mode={lifecycle?.mode ?? null}
        poolName={lifecycle?.pool ?? null}
        onClose={() => setLifecycle(null)}
        onDone={() => void load()}
      />
      <CreatePoolModal
        open={creating}
        disks={disks ?? []}
        onClose={() => setCreating(false)}
        onCreated={() => {
          setCreating(false);
          void load();
        }}
      />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

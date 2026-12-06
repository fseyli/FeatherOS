import { useEffect, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { formatBytes } from "../lib/format";
import { href } from "../lib/router";
import { useAuth } from "../store/auth";
import { Icon } from "./icons";

interface RestartReport {
  cause: string;
  unexpected: boolean;
  title: string;
  detail: string;
  lastLogAt: number | null;
  evidence: string[];
  memoryKills: { at: number | null; process: string }[];
  crashExcerpt: string | null;
  dismissed: boolean;
  uptimeSecs: number;
  requestedBy?: { username: string | null; action: string };
}

const when = (t: number | null) => (t ? new Date(t * 1000).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit", day: "numeric", month: "short" }) : "");

/** "Why did my server restart?" — shown after an unexpected restart in the last week. */
export function RestartNotice() {
  const [r, setR] = useState<RestartReport | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    void api<RestartReport>("/system/restart-report").then(setR).catch(() => setR(null));
  }, []);
  if (!r || r.dismissed || !r.unexpected || r.uptimeSecs > 7 * 86400) return null;
  const dismiss = async () => {
    await api("/system/restart-report/dismiss", { method: "POST" }).catch(() => undefined);
    setR({ ...r, dismissed: true });
  };
  return (
    <section className="card mb-5 animate-enter border-amber/40" aria-labelledby="restart-title">
      <div className="flex items-start gap-4">
        <span className="flex size-11 flex-none items-center justify-center rounded-[15px] bg-amber-soft text-amber-ink">
          <Icon name="power" size={20} />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Why your server restarted</p>
          <h2 id="restart-title" className="text-[18px] font-semibold">{r.title}</h2>
          <p className="mt-1 text-[14px] text-body">
            {r.detail}
            {r.lastLogAt ? ` Last sign of life: ${when(r.lastLogAt)}.` : ""}
          </p>
          {r.memoryKills.length > 0 && (
            <p className="mt-2 text-[13.5px] text-body">
              Before that, Linux stopped {r.memoryKills.map((k) => <span key={`${k.process}${k.at}`} className="font-semibold">{k.process}</span>).reduce<React.ReactNode[]>((a, n, i) => (i ? [...a, ", ", n] : [n]), [])} because the server ran out of memory.
            </p>
          )}
          <div className="mt-3 flex flex-wrap gap-2">
            {(r.evidence.length > 0 || r.crashExcerpt) && (
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => setOpen((o) => !o)}>
                {open ? "Hide details" : "Show what the log says"}
              </button>
            )}
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => void dismiss()}>
              Got it
            </button>
          </div>
          {open && (
            <pre className="mt-3 max-h-64 overflow-auto rounded-xl bg-subtle p-3 font-mono text-[12px] leading-relaxed whitespace-pre-wrap text-body">
              {[...r.evidence, ...(r.crashExcerpt ? ["", r.crashExcerpt] : [])].join("\n")}
            </pre>
          )}
        </div>
      </div>
    </section>
  );
}

interface Protection {
  folders: { folder: string; bytes: number | null; copies: number; offsite: boolean }[];
  unprotected: number;
  withoutOffsite: number;
}
interface StorageInsight {
  measuredDay: number | null;
  folders: { folder: string; class: Klass; bytes: number; files: number; growth: number | null; growthDays: number | null }[];
  totals: Record<Klass, number>;
  volumes: { mount: string; free: number; threshold: number; days: number | null }[];
}
type Klass = "irreplaceable" | "important" | "replaceable";

const KLASS: Record<Klass, { label: string; tone: string }> = {
  irreplaceable: { label: "Can't be replaced", tone: "bg-ink text-white" },
  important: { label: "App data", tone: "bg-subtle text-ink" },
  replaceable: { label: "Can be re-downloaded", tone: "bg-subtle text-muted" },
};

/** Irreplaceable data first: how many copies exist, what is growing, and when disks fill up. */
export function ProtectionCard() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [p, setP] = useState<Protection | null>(null);
  const [st, setSt] = useState<StorageInsight | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => {
    void api<Protection>("/insights/protection").then(setP).catch((e) => setError(errorMessage(e)));
    void api<StorageInsight>("/insights/storage").then(setSt).catch((e) => setError(errorMessage(e)));
  };
  useEffect(load, []);

  const mark = async (path: string, klass: string) => {
    try {
      await api("/insights/protection", { method: "PUT", body: { path, class: klass } });
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const soonest = st?.volumes.filter((v) => v.days !== null).sort((a, b) => (a.days ?? 0) - (b.days ?? 0))[0];
  const growers = (st?.folders ?? []).filter((f) => (f.growth ?? 0) > 0).sort((a, b) => (b.growth ?? 0) - (a.growth ?? 0)).slice(0, 3);

  return (
    <section className="card mt-5 animate-enter" aria-labelledby="protect-title">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">What can't be replaced</p>
          <h2 id="protect-title" className="text-[18px] font-semibold">
            {p ? (p.unprotected > 0 ? `${p.unprotected} folder${p.unprotected === 1 ? "" : "s"} with only one copy` : p.withoutOffsite > 0 ? "Backed up, but not off-site" : "Irreplaceable data is safe") : "Checking…"}
          </h2>
          <p className="mt-0.5 text-[13.5px] text-muted">
            Phone and PC backups, documents and personal photos come first. Movies and downloads can be fetched again, so they don't count here.
          </p>
        </div>
        {st && (
          <div className="flex gap-2 text-[12.5px]">
            {(Object.keys(KLASS) as Klass[]).map((k) => (
              <span key={k} className={`rounded-full px-3 py-1.5 font-medium ${KLASS[k].tone}`}>
                {KLASS[k].label} · {formatBytes(st.totals[k] ?? 0)}
              </span>
            ))}
          </div>
        )}
      </div>

      {p && p.folders.length > 0 && (
        <ul className="mt-4 divide-y divide-line">
          {p.folders.map((f) => (
            <li key={f.folder} className="flex flex-wrap items-center gap-3 py-2.5 text-[14px]">
              <Icon name={f.copies > 1 ? "cloudCheck" : "alert"} size={18} className={f.copies > 1 ? "text-ink" : "text-rose"} />
              <span className="min-w-0 flex-1 truncate font-medium">{f.folder}</span>
              {f.bytes !== null && <span className="text-muted">{formatBytes(f.bytes)}</span>}
              <span className={`rounded-full px-2.5 py-1 text-[12px] font-semibold ${f.copies > 1 ? "bg-subtle text-ink" : "bg-rose-soft text-rose"}`}>
                {f.copies} cop{f.copies === 1 ? "y" : "ies"}
                {f.offsite ? " · 1 off-site" : ""}
              </span>
              {f.copies === 1 && isAdmin && (
                <a className="text-[12.5px] font-semibold text-teal" href={href("backup")}>
                  Back it up
                </a>
              )}
            </li>
          ))}
        </ul>
      )}

      {st && (soonest || growers.length > 0) && (
        <div className="mt-4 grid gap-3 sm:grid-cols-2">
          {soonest && (
            <div className="rounded-[16px] bg-subtle px-4 py-3">
              <p className="text-[12px] font-semibold text-muted uppercase">Disk-full estimate</p>
              <p className="text-[14.5px] font-semibold">
                {soonest.mount}: about {Math.round(soonest.days ?? 0)} days to {soonest.threshold}% full
              </p>
              <p className="text-[12.5px] text-muted">A straight line through the last 30 days. It's an estimate, not a promise.</p>
            </div>
          )}
          {growers.length > 0 && (
            <div className="rounded-[16px] bg-subtle px-4 py-3">
              <p className="text-[12px] font-semibold text-muted uppercase">Growing fastest</p>
              {growers.map((g) => (
                <p key={g.folder} className="text-[13.5px]">
                  <span className="font-semibold">{g.folder}</span> +{formatBytes(g.growth ?? 0)}
                  <span className="text-muted"> in {g.growthDays ?? 0} days</span>
                </p>
              ))}
            </div>
          )}
        </div>
      )}

      {st && st.measuredDay === null && <p className="mt-4 text-[13px] text-muted">Folder sizes are measured once a day; the first results appear within a few minutes of starting.</p>}

      {isAdmin && st && st.folders.length > 0 && (
        <details className="mt-4">
          <summary className="cursor-pointer text-[13px] font-semibold text-teal">Change what counts as irreplaceable</summary>
          <ul className="mt-2 divide-y divide-line">
            {st.folders.map((f) => (
              <li key={f.folder} className="flex items-center gap-3 py-2 text-[13.5px]">
                <span className="min-w-0 flex-1 truncate">{f.folder}</span>
                <span className="text-muted">{formatBytes(f.bytes)}</span>
                <select
                  className="rounded-lg border border-line bg-surface px-2 py-1 text-[13px]"
                  value={f.class}
                  aria-label={`Protection for ${f.folder}`}
                  onChange={(e) => void mark(f.folder, e.target.value)}
                >
                  <option value="irreplaceable">Can't be replaced</option>
                  <option value="important">App data</option>
                  <option value="replaceable">Can be re-downloaded</option>
                </select>
              </li>
            ))}
          </ul>
        </details>
      )}

      {error && <p className="mt-3 text-[13px] text-rose">{error}</p>}
    </section>
  );
}

interface GrabStatus {
  configured: boolean;
  uuid?: string;
  present?: boolean;
  lastRunAt?: number | null;
  lastStatus?: string;
  daysSince?: number | null;
}
interface DiskPart {
  name: string;
  path: string;
  size: number;
  fstype: string | null;
  label: string | null;
  uuid: string | null;
}
interface DiskInfo {
  name: string;
  model: string | null;
  kind: string;
  removable: boolean;
  usage: string;
  partitions: DiskPart[];
}

/** Grab-and-go drive: an encrypted USB copy of everything irreplaceable. */
export function GrabAndGoCard() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [g, setG] = useState<GrabStatus | null>(null);
  const [setup, setSetup] = useState(false);
  const [parts, setParts] = useState<(DiskPart & { model: string | null })[]>([]);
  const [uuid, setUuid] = useState("");
  const [pass, setPass] = useState("");
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const load = () => void api<GrabStatus>("/insights/grab-and-go").then(setG).catch(() => setG(null));
  useEffect(load, []);

  const openSetup = async () => {
    setSetup(true);
    setMsg(null);
    try {
      const disks = await api<DiskInfo[]>("/storage/disks");
      const usb = disks
        .filter((d) => d.kind === "usb" || d.removable)
        .flatMap((d) => d.partitions.filter((p) => p.uuid && p.fstype).map((p) => ({ ...p, model: d.model })));
      setParts(usb);
      if (usb[0]?.uuid) setUuid(usb[0].uuid);
    } catch (e) {
      setMsg({ ok: false, text: errorMessage(e) });
    }
  };

  const save = async () => {
    setBusy(true);
    setMsg(null);
    try {
      await api("/insights/grab-and-go", { body: { uuid, passphrase: pass } });
      setPass("");
      setSetup(false);
      setMsg({ ok: true, text: "Set up. The first copy has started; it shows under Backup." });
      load();
    } catch (e) {
      setMsg({ ok: false, text: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const eject = async () => {
    setBusy(true);
    try {
      await api("/insights/grab-and-go/eject", { method: "POST" });
      setMsg({ ok: true, text: "Safe to unplug." });
    } catch (e) {
      setMsg({ ok: false, text: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  if (!g) return null;
  const stale = g.configured && (g.daysSince === null || g.daysSince === undefined || g.daysSince > 30);
  return (
    <section className="card mt-5 animate-enter" aria-labelledby="grab-title">
      <div className="flex flex-wrap items-start gap-4">
        <span className={`flex size-11 flex-none items-center justify-center rounded-[15px] ${stale ? "bg-amber-soft text-amber-ink" : "bg-ink text-white"}`}>
          <Icon name="hdd" size={20} />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Grab-and-go drive</p>
          <h2 id="grab-title" className="text-[18px] font-semibold">
            {!g.configured
              ? "Keep an emergency copy on a USB drive"
              : g.present
                ? g.lastStatus === "running"
                  ? "Copying to the drive…"
                  : "Drive plugged in"
                : stale
                  ? `Plug in the drive: last copy ${g.daysSince ?? "never"}${g.daysSince != null ? " days ago" : ""}`
                  : `Last copy ${g.daysSince === 0 ? "today" : `${g.daysSince} days ago`}`}
          </h2>
          <p className="mt-0.5 text-[13.5px] text-muted">
            {g.configured
              ? "Plug it into the server and Feather refreshes it by itself. Keep it somewhere else the rest of the time."
              : "Feather copies everything irreplaceable to it, encrypted. Anyone with the passphrase can read it on any computer, even without Feather."}
          </p>
          {isAdmin && (
            <div className="mt-3 flex flex-wrap gap-2">
              {!setup && (
                <button type="button" className="btn btn-sm" onClick={() => void openSetup()}>
                  {g.configured ? "Use a different drive" : "Set up a drive"}
                </button>
              )}
              {g.configured && g.present && (
                <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void eject()}>
                  Safely remove
                </button>
              )}
            </div>
          )}
          {setup && (
            <div className="mt-4 flex flex-col gap-3">
              {parts.length === 0 ? (
                <p className="rounded-xl bg-subtle px-3.5 py-2.5 text-[13px]">
                  No USB drive found. Plug one in (formatted as ext4, exFAT or NTFS) and try again.
                </p>
              ) : (
                <label className="field">
                  Drive
                  <select value={uuid} onChange={(e) => setUuid(e.target.value)}>
                    {parts.map((p) => (
                      <option key={p.uuid ?? p.path} value={p.uuid ?? ""}>
                        {(p.label || p.model || p.name) + ` · ${formatBytes(p.size)} · ${p.fstype}`}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <label className="field">
                Passphrase (write it down: without it the copy can't be opened)
                <input type="password" autoComplete="new-password" value={pass} onChange={(e) => setPass(e.target.value)} minLength={10} />
              </label>
              <div className="flex gap-2">
                <button type="button" className="btn btn-sm" disabled={busy || !uuid || pass.length < 10} onClick={() => void save()}>
                  {busy ? "Setting up…" : "Set up and copy now"}
                </button>
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => setSetup(false)}>
                  Cancel
                </button>
              </div>
            </div>
          )}
          {msg && <p className={`mt-3 text-[13px] font-medium ${msg.ok ? "text-ink" : "text-rose"}`}>{msg.text}</p>}
        </div>
      </div>
    </section>
  );
}

interface Receipts {
  count: number;
  visitors: number;
  receipts: { ts: number; ip: string | null; agent: string | null; action: string }[];
}

const agentName = (a: string | null) => {
  if (!a) return "Unknown device";
  const b = /Edg\//.test(a) ? "Edge" : /Firefox\//.test(a) ? "Firefox" : /Chrome\//.test(a) ? "Chrome" : /Safari\//.test(a) ? "Safari" : /curl|wget/i.test(a) ? "A script" : "A browser";
  const o = /Windows/.test(a) ? "Windows" : /Android/.test(a) ? "Android" : /iPhone|iPad/.test(a) ? "iOS" : /Mac OS|Macintosh/.test(a) ? "Mac" : /Linux/.test(a) ? "Linux" : "";
  return o ? `${b} on ${o}` : b;
};

/** "Who opened it": every open and download of one share link. */
export function ShareReceipts({ kind, id }: { kind: "files" | "gallery"; id: number }) {
  const [r, setR] = useState<Receipts | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (open && !r) void api<Receipts>(`/insights/share-receipts?kind=${kind}&id=${id}`).then(setR).catch(() => setR({ count: 0, visitors: 0, receipts: [] }));
  }, [open, r, kind, id]);
  return (
    <div className="mt-1">
      <button type="button" className="text-xs font-semibold text-teal" onClick={() => setOpen((o) => !o)}>
        {open ? "Hide who opened it" : "Who opened it?"}
      </button>
      {open && r && (
        <div className="mt-1.5 rounded-xl bg-subtle px-3 py-2 text-xs">
          {r.count === 0 ? (
            <p className="text-muted">Nobody has opened this link yet.</p>
          ) : (
            <>
              <p className="font-semibold">
                {r.count} time{r.count === 1 ? "" : "s"} by about {r.visitors} {r.visitors === 1 ? "person" : "people"}
              </p>
              <ul className="mt-1 max-h-40 overflow-auto">
                {r.receipts.map((x, i) => (
                  <li key={i} className="py-0.5 text-body">
                    {new Date(x.ts * 1000).toLocaleString()} · {x.action === "download" ? "downloaded" : "opened"} · {agentName(x.agent)}
                    {x.ip ? ` · ${x.ip}` : ""}
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      )}
    </div>
  );
}

interface Internet {
  checks: number;
  uptimePercent: number | null;
  avgLatencyMs: number | null;
  outages: { start: number; end: number; minutes: number }[];
  latest: { ts: number; ok: boolean; latencyMs: number | null } | null;
  speedTest: boolean;
  speedTests: { ts: number; downMbps: number | null; upMbps: number | null; error: string | null }[];
}

/** Internet watchdog: "Is it the server or the internet?" */
export function InternetCard() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [n, setN] = useState<Internet | null>(null);
  const load = () => void api<Internet>("/insights/internet").then(setN).catch(() => setN(null));
  useEffect(load, []);
  if (!n) return null;
  const longest = n.outages.reduce((m, o) => Math.max(m, o.minutes), 0);
  const lastTest = n.speedTests[0];
  return (
    <section className="card mt-5 animate-enter" aria-labelledby="net-title">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Internet</p>
          <h2 id="net-title" className="text-[18px] font-semibold">
            {n.latest ? (n.latest.ok ? "Connected" : "No internet right now") : "Checking…"}
            {n.checks > 0 && ` · ${n.outages.length} outage${n.outages.length === 1 ? "" : "s"} this week`}
          </h2>
          <p className="mt-0.5 text-[13.5px] text-muted">
            The server checks its connection once a minute (to 1.1.1.1 and 9.9.9.9).
            {n.uptimePercent !== null && ` Online ${n.uptimePercent.toFixed(2)}% of the time`}
            {longest > 0 && `, longest outage ${longest} min`}
            {n.avgLatencyMs !== null && `, ${n.avgLatencyMs} ms to connect`}.
          </p>
        </div>
        <a className="btn btn-secondary btn-sm" href="/api/insights/internet/report">
          Report for your provider
        </a>
      </div>
      {n.outages.length > 0 && (
        <ul className="mt-3 divide-y divide-line text-[13.5px]">
          {n.outages.slice(0, 5).map((o) => (
            <li key={o.start} className="flex justify-between py-1.5">
              <span>{new Date(o.start * 1000).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}</span>
              <span className="text-muted">{o.minutes} min</span>
            </li>
          ))}
        </ul>
      )}
      <div className="mt-3 flex flex-wrap items-center gap-3 text-[13px]">
        {lastTest && (
          <span className="rounded-full bg-subtle px-3 py-1.5">
            Last speed test: ↓ {lastTest.downMbps?.toFixed(0) ?? "—"} · ↑ {lastTest.upMbps?.toFixed(0) ?? "—"} Mbit/s
          </span>
        )}
        {isAdmin && (
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={n.speedTest}
              onChange={(e) => void api("/insights/internet", { method: "PUT", body: { speedTest: e.target.checked } }).then(load)}
            />
            Nightly speed test at 03:00 UTC (uses speed.cloudflare.com, about 35 MB)
          </label>
        )}
      </div>
    </section>
  );
}

interface Dupes {
  running: boolean;
  finishedAt: number | null;
  scanned?: number;
  reclaimable?: number;
  groups: { size: number; files: string[] }[];
}

/** Space reclaimer: exact duplicate files; keep one, link or bin the rest. */
export function ReclaimCard() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [d, setD] = useState<Dupes | null>(null);
  const [keep, setKeep] = useState<Record<number, string>>({});
  const [msg, setMsg] = useState<string | null>(null);
  const load = () => void api<Dupes>("/insights/duplicates").then(setD).catch(() => setD(null));
  useEffect(load, []);
  useEffect(() => {
    if (!d?.running) return;
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, [d?.running]);
  if (!isAdmin || !d) return null;
  const resolve = async (i: number, mode: "link" | "trash") => {
    const g = d.groups[i];
    if (!g) return;
    const k = keep[i] ?? g.files[0];
    try {
      const r = await api<{ freed: number }>("/insights/duplicates/resolve", { body: { keep: k, remove: g.files.filter((f) => f !== k), mode } });
      setMsg(`Freed ${formatBytes(r.freed)}.`);
      load();
    } catch (e) {
      setMsg(errorMessage(e));
    }
  };
  return (
    <section className="card mt-5 animate-enter" aria-labelledby="reclaim-title">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Space reclaimer</p>
          <h2 id="reclaim-title" className="text-[18px] font-semibold">
            {d.running
              ? `Looking for duplicates… ${d.scanned ?? 0} files checked`
              : d.finishedAt
                ? d.groups.length
                  ? `${formatBytes(d.reclaimable ?? 0)} in duplicate files`
                  : "No duplicate files found"
                : "Find files stored more than once"}
          </h2>
          <p className="mt-0.5 text-[13.5px] text-muted">
            Exact copies only (same bytes, files over 1 MB). You choose which copy to keep. Similar photos are under Gallery → Duplicates.
          </p>
        </div>
        <button type="button" className="btn btn-sm" disabled={d.running} onClick={() => void api("/insights/duplicates/scan", { method: "POST" }).then(load)}>
          {d.finishedAt ? "Scan again" : "Scan now"}
        </button>
      </div>
      {msg && <p className="mt-2 text-[13px] text-muted">{msg}</p>}
      {d.groups.slice(0, 20).map((g, i) => (
        <div key={g.files.join("|")} className="mt-3 rounded-[16px] border border-line px-4 py-3">
          <p className="text-[13px] font-semibold">
            {g.files.length} copies · {formatBytes(g.size)} each
          </p>
          {g.files.map((f) => (
            <label key={f} className="mt-1 flex items-center gap-2 text-[13.5px]">
              <input type="radio" name={`keep-${i}`} checked={(keep[i] ?? g.files[0]) === f} onChange={() => setKeep({ ...keep, [i]: f })} />
              <span className="truncate">{f}</span>
              {(keep[i] ?? g.files[0]) === f && <span className="rounded-full bg-ink px-2 py-0.5 text-[11px] text-white">keep</span>}
            </label>
          ))}
          <div className="mt-2 flex gap-2">
            <button type="button" className="btn btn-sm" onClick={() => void resolve(i, "link")}>
              Link the others to it
            </button>
            <button type="button" className="btn btn-secondary btn-sm" onClick={() => void resolve(i, "trash")}>
              Move the others to the Recycle Bin
            </button>
          </div>
        </div>
      ))}
    </section>
  );
}

interface Buddy {
  id: number;
  name: string;
  quotaBytes: number;
  usedBytes: number;
  lastUsedAt: number | null;
}

/** Buddy backup: host a friend's encrypted off-site backup (they host yours). */
export function BuddyCard() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [list, setList] = useState<Buddy[]>([]);
  const [name, setName] = useState("");
  const [gb, setGb] = useState(500);
  const [made, setMade] = useState<{ name: string; url: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => void api<Buddy[]>("/buddies").then(setList).catch(() => setList([]));
  useEffect(load, []);
  if (!isAdmin) return null;
  const add = async () => {
    setError(null);
    try {
      const r = await api<{ user: string; secret: string; path: string }>("/buddies", { body: { name: name.trim(), quotaGb: gb } });
      const host = location.host;
      setMade({ name: name.trim(), url: `rest:${location.protocol}//${r.user}:${r.secret}@${host}${r.path}` });
      setName("");
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  return (
    <section className="card mt-5" aria-labelledby="buddy-title">
      <p className="text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Buddy backup</p>
      <h2 id="buddy-title" className="text-[18px] font-semibold">Swap off-site backups with a friend</h2>
      <p className="mt-0.5 text-[13.5px] text-muted">
        Host a friend's backup here and they host yours: off-site copies with no cloud bill. Their backup is encrypted with their own key, so you can't read it, and it can't grow past the space you set.
      </p>
      {list.length > 0 && (
        <ul className="mt-3 divide-y divide-line">
          {list.map((b) => (
            <li key={b.id} className="flex items-center gap-3 py-2.5 text-[14px]">
              <span className="flex-1 font-medium">{b.name}</span>
              <span className="text-muted">
                {formatBytes(b.usedBytes)} of {formatBytes(b.quotaBytes)}
                {b.lastUsedAt ? ` · last backup ${new Date(b.lastUsedAt * 1000).toLocaleDateString()}` : " · no backup yet"}
              </span>
              <button type="button" className="text-[12.5px] text-rose" onClick={() => void api(`/buddies/${b.id}`, { method: "DELETE" }).then(load).catch((e) => setError(errorMessage(e)))}>
                Stop hosting
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="mt-3 flex flex-wrap items-end gap-2">
        <label className="field min-w-[180px] flex-1">
          Friend's name
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="Alex" />
        </label>
        <label className="field w-32">
          Space (GB)
          <input type="number" min={1} value={gb} onChange={(e) => setGb(Number(e.target.value))} />
        </label>
        <button type="button" className="btn btn-sm" disabled={!name.trim()} onClick={() => void add()}>
          Host a friend
        </button>
      </div>
      {made && (
        <div className="mt-3 rounded-[16px] bg-amber-soft px-4 py-3 text-amber-ink">
          <p className="text-[13.5px] font-semibold">Send this address to {made.name} (shown once)</p>
          <p className="mt-1 font-mono text-[12.5px] break-all">{made.url}</p>
          <p className="mt-1 text-[12.5px]">
            They add it in their Feather under Backup → Add destination → "Feather peer", with a passphrase only they know. If you reach this server through a remote address, replace {location.host} with it.
          </p>
        </div>
      )}
      {error && <p className="mt-2 text-[13px] text-rose">{error}</p>}
    </section>
  );
}

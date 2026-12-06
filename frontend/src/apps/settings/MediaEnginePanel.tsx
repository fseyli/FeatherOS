import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Icon } from "../../components/icons";
import { Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";

interface EngineSettings {
  workers: number;
  watch: boolean;
  rescanHours: number;
  paused: boolean;
  hwaccel: "auto" | "off" | "vaapi" | "qsv" | "nvenc";
}

interface Encoder {
  api: "vaapi" | "qsv" | "nvenc";
  name: string;
  works: boolean;
  error: string | null;
}

interface EngineStatus {
  tools: { vips: boolean; ffmpeg: boolean; ffprobe: boolean };
  settings: EngineSettings;
  pending: number;
  ready: number;
  failed: number;
  failures: { id: number; kind: string; path: string; error: string | null }[];
  busyWorkers: number;
  runningWorkers: number;
  activity: { processed: number; failed: number; lastError: string | null; lastAutoScan: number | null };
  watch: { active: boolean; folders: number; error: string | null };
  cacheBytes: number;
  placesLoaded: boolean | null;
  hardware: { devices: string[]; encoders: Encoder[]; checkedAt: number } | null;
  selectedEncoder: string | null;
}

const ENCODER_LABEL: Record<string, string> = { vaapi: "VA-API (Intel / AMD)", qsv: "Intel Quick Sync", nvenc: "NVIDIA NVENC" };

function ago(epoch: number | null) {
  if (!epoch) return "not yet";
  const mins = Math.round((Date.now() / 1000 - epoch) / 60);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins} min ago`;
  const hours = Math.round(mins / 60);
  return hours < 48 ? `${hours} h ago` : new Date(epoch * 1000).toLocaleDateString();
}

function Stat({ label, value, note }: { label: string; value: string; note?: string }) {
  return (
    <div className="rounded-2xl bg-[var(--surface-2)] p-3.5">
      <p className="text-xs text-muted">{label}</p>
      <p className="mt-1 font-display text-2xl font-extrabold tabular-nums text-ink">{value}</p>
      {note && <p className="mt-0.5 text-xs text-muted">{note}</p>}
    </div>
  );
}

function ToolRow({ ok, name, purpose, missing }: { ok: boolean; name: string; purpose: string; missing: string }) {
  return (
    <li className="flex items-start gap-3 py-2.5">
      <span className={`mt-0.5 grid size-6 flex-none place-items-center rounded-lg ${ok ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"}`}>
        <Icon name={ok ? "check" : "alert"} size={14} />
      </span>
      <div className="min-w-0">
        <p className="text-[13.5px] font-semibold text-ink">{name} <span className="font-normal text-muted">· {ok ? "installed" : "not installed"}</span></p>
        <p className="text-xs text-muted">{ok ? purpose : missing}</p>
      </div>
    </li>
  );
}

/** Settings → Media engine: health, controls and troubleshooting for Gallery, Movies and Music. */
export function MediaEnginePanel() {
  const [status, setStatus] = useState<EngineStatus | null>(null);
  const [draft, setDraft] = useState<EngineSettings | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      const next = await api<EngineStatus>("/v1/media/engine");
      setStatus(next);
      setDraft((d) => d ?? next.settings);
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // Refresh quickly while work is queued, slowly otherwise.
  useEffect(() => {
    const working = (status?.pending ?? 0) > 0 || (status?.busyWorkers ?? 0) > 0;
    const timer = window.setInterval(() => void load(), working ? 3000 : 15000);
    return () => window.clearInterval(timer);
  }, [load, status?.pending, status?.busyWorkers]);

  const run = async (key: string, action: () => Promise<string>) => {
    setBusy(key);
    setMsg(null);
    try {
      setMsg({ tone: "ok", text: await action() });
      await load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    } finally {
      setBusy(null);
    }
  };

  const save = (e: FormEvent) => {
    e.preventDefault();
    if (!draft) return;
    void run("save", async () => {
      const saved = await api<EngineSettings>("/v1/media/engine/settings", { method: "PUT", body: draft });
      setDraft(saved);
      return "Media engine settings saved.";
    });
  };

  if (!status || !draft) {
    return (
      <section className="card flex flex-col gap-4" aria-busy="true">
        {msg ? <Notice tone={msg.tone}>{msg.text}</Notice> : <div className="skeleton h-40 rounded-2xl" />}
      </section>
    );
  }

  const total = status.pending + status.ready + status.failed;
  const done = total ? Math.round(((status.ready + status.failed) / total) * 100) : 100;
  const working = status.pending > 0 && !status.settings.paused;
  const hw = status.hardware;

  return (
    <div className="flex flex-col gap-5">
      <section className="card flex flex-col gap-4">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="font-display text-base font-bold">Media engine</h2>
            <p className="text-xs text-muted">Reads photo, video and music details and makes previews for Gallery, Movies and Music. Your files are never changed.</p>
          </div>
          <span className={`chip ${status.settings.paused ? "bg-amber-soft text-amber-ink" : working ? "bg-blue-soft text-blue" : "bg-green-soft text-green-ink"}`}>
            {status.settings.paused ? "Paused" : working ? `Working · ${done}%` : "Up to date"}
          </span>
        </div>
        {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
        {working && (
          <div className="h-2 overflow-hidden rounded-full bg-[var(--surface-3)]" role="progressbar" aria-valuenow={done} aria-valuemin={0} aria-valuemax={100} aria-label="Media processing progress">
            <div className="h-full rounded-full bg-ink transition-[width] duration-500" style={{ width: `${done}%` }} />
          </div>
        )}
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          <Stat label="Ready" value={status.ready.toLocaleString()} />
          <Stat label="Waiting" value={status.pending.toLocaleString()} note={`${status.busyWorkers} of ${status.runningWorkers} workers busy`} />
          <Stat label="Problems" value={status.failed.toLocaleString()} note={status.failures.length ? "See the list below" : undefined} />
          <Stat label="Preview cache" value={formatBytes(status.cacheBytes)} note={`Last automatic scan ${ago(status.activity.lastAutoScan)}`} />
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn btn-secondary" aria-busy={busy === "retry"} disabled={!!busy || status.failed === 0}
            onClick={() => void run("retry", async () => `${(await api<{ count: number }>("/v1/media/engine/retry", { method: "POST" })).count} item(s) queued again.`)}>
            <Icon name="refresh" size={16} /> Retry problems
          </button>
          <button type="button" className="btn btn-secondary" aria-busy={busy === "rebuild"} disabled={!!busy || total === 0}
            onClick={() => void run("rebuild", async () => `${(await api<{ count: number }>("/v1/media/engine/rebuild", { method: "POST", body: {} })).count.toLocaleString()} item(s) will be read again.`)}>
            <Icon name="layers" size={16} /> Rebuild all previews
          </button>
          <button type="button" className="btn btn-secondary" aria-busy={busy === "check"} disabled={!!busy}
            onClick={() => void run("check", async () => {
              const next = await api<EngineStatus>("/v1/media/engine/check", { method: "POST" });
              setStatus(next);
              return "Media tools and hardware encoders checked again.";
            })}>
            <Icon name="search" size={16} /> Check tools and hardware
          </button>
        </div>
      </section>

      <div className="grid items-start gap-5 xl:grid-cols-2">
        <section className="card">
          <h3 className="font-display text-[15px] font-bold">Tools on this server</h3>
          <ul className="mt-1 divide-y divide-line">
            <ToolRow ok={status.tools.vips} name="libvips" purpose="Fast previews for JPEG, HEIC, AVIF, TIFF and camera RAW photos."
              missing="JPEG, PNG, WebP, GIF and TIFF still work. Install libvips-tools for HEIC, AVIF and RAW previews." />
            <ToolRow ok={status.tools.ffmpeg} name="FFmpeg" purpose="Video thumbnails and playback for formats browsers cannot play."
              missing="Videos have no thumbnails and some formats will not play until FFmpeg is installed." />
            <ToolRow ok={status.tools.ffprobe} name="FFprobe" purpose="Reads video codecs, audio tracks, subtitles and chapters."
              missing="Video details such as audio tracks and subtitles stay empty." />
          </ul>
          <div className="mt-3 rounded-2xl bg-[var(--surface-2)] p-3.5 text-xs text-muted">
            <p className="font-semibold text-ink">Place names</p>
            <p className="mt-0.5">
              {status.placesLoaded === true && "Photos with GPS get a town and country from the offline GeoNames list. Locations never leave this server."}
              {status.placesLoaded === false && "The offline GeoNames list is not installed, so photos keep their coordinates without a place name."}
              {status.placesLoaded === null && "Loaded the first time a photo with GPS is processed."}
            </p>
          </div>
        </section>

        <section className="card">
          <h3 className="font-display text-[15px] font-bold">Hardware video encoding</h3>
          <p className="text-xs text-muted">Converting videos on the graphics chip uses far less processor time than doing it in software.</p>
          {!hw && <p className="mt-3 text-[13px] text-muted">{status.tools.ffmpeg ? "Not checked yet." : "Needs FFmpeg."}</p>}
          {hw && hw.encoders.length === 0 && (
            <p className="mt-3 text-[13px] text-muted">{hw.devices.length ? "The graphics device was found, but FFmpeg has no hardware encoder for it." : "No supported graphics device was found, so videos are converted in software."}</p>
          )}
          {hw && hw.encoders.length > 0 && (
            <ul className="mt-2 divide-y divide-line">
              {hw.encoders.map((e) => (
                <li key={e.api} className="flex items-start gap-3 py-2.5">
                  <span className={`mt-0.5 grid size-6 flex-none place-items-center rounded-lg ${e.works ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                    <Icon name={e.works ? "check" : "close"} size={14} />
                  </span>
                  <div className="min-w-0">
                    <p className="text-[13.5px] font-semibold text-ink">{ENCODER_LABEL[e.api]}{status.selectedEncoder === e.api && <span className="chip ml-2 bg-ink text-surface">In use</span>}</p>
                    <p className="break-words text-xs text-muted">{e.works ? `${e.name} passed a test encode.` : `Test encode failed: ${e.error ?? "unknown error"}`}</p>
                  </div>
                </li>
              ))}
            </ul>
          )}
          {hw && <p className="mt-2 text-xs text-muted">Checked {ago(hw.checkedAt)}{hw.devices.length ? ` · ${hw.devices.join(", ")}` : ""}</p>}
        </section>
      </div>

      <section className="card">
        <h3 className="font-display text-[15px] font-bold">Settings</h3>
        <form onSubmit={save} className="mt-3 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <label className="field">
            Background workers
            <select value={draft.workers} onChange={(e) => setDraft({ ...draft, workers: Number(e.target.value) })}>
              {[1, 2, 3, 4, 6, 8].map((n) => <option key={n} value={n}>{n} {n === 1 ? "worker (gentlest)" : "workers"}</option>)}
            </select>
          </label>
          <label className="field">
            Full rescan
            <select value={draft.rescanHours} onChange={(e) => setDraft({ ...draft, rescanHours: Number(e.target.value) })}>
              <option value={0}>Never (rely on folder watching)</option>
              <option value={6}>Every 6 hours</option>
              <option value={12}>Every 12 hours</option>
              <option value={24}>Every day</option>
              <option value={72}>Every 3 days</option>
              <option value={168}>Every week</option>
            </select>
          </label>
          <label className="field">
            Hardware video encoding
            <select value={draft.hwaccel} onChange={(e) => setDraft({ ...draft, hwaccel: e.target.value as EngineSettings["hwaccel"] })}>
              <option value="auto">Automatic (use a working encoder)</option>
              <option value="off">Off (software only)</option>
              <option value="vaapi">VA-API (Intel / AMD)</option>
              <option value="qsv">Intel Quick Sync</option>
              <option value="nvenc">NVIDIA NVENC</option>
            </select>
          </label>
          <div className="flex flex-col justify-end gap-2.5 pb-1">
            <label className="flex items-center gap-2.5 text-[13px] text-body">
              <input type="checkbox" className="size-4 accent-teal" checked={draft.watch} onChange={(e) => setDraft({ ...draft, watch: e.target.checked })} />
              Add new and changed files automatically
            </label>
            <label className="flex items-center gap-2.5 text-[13px] text-body">
              <input type="checkbox" className="size-4 accent-teal" checked={draft.paused} onChange={(e) => setDraft({ ...draft, paused: e.target.checked })} />
              Pause background processing
            </label>
          </div>
          {status.watch.error && <div className="sm:col-span-2"><Notice tone="warn">{status.watch.error}. Scheduled rescans run every 30 minutes instead.</Notice></div>}
          {status.settings.watch && status.watch.active && <p className="text-xs text-muted sm:col-span-2">Watching {status.watch.folders} library folder{status.watch.folders === 1 ? "" : "s"} for changes.</p>}
          <div className="sm:col-span-2">
            <button type="submit" className="btn btn-primary" aria-busy={busy === "save"} disabled={!!busy}>Save settings</button>
          </div>
        </form>
      </section>

      {status.failures.length > 0 && (
        <section className="card">
          <h3 className="font-display text-[15px] font-bold">Files with problems</h3>
          <p className="text-xs text-muted">Originals are untouched. Most problems are unsupported formats or damaged files.</p>
          <ul className="mt-2 divide-y divide-line">
            {status.failures.map((f) => (
              <li key={f.id} className="py-2.5">
                <p className="truncate font-mono text-[12.5px] text-ink" title={f.path}>{f.path}</p>
                <p className="text-xs text-muted">{f.error}</p>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

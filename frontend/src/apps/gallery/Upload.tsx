import { useEffect, useRef, useState } from "react";
import { create } from "zustand";
import { Icon } from "../../components/icons";
import { Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { G } from "./api";

const CHUNK = 8 * 1024 * 1024;
const ACCEPT = /\.(jpe?g|png|webp|gif|bmp|tiff?|heic|heif|avif|dng|cr2|cr3|nef|arw|orf|rw2|raf|mp4|m4v|mov|mkv|webm|avi|mpe?g|ts|m2ts|3gp)$/i;

type Status = "waiting" | "checking" | "duplicate" | "uploading" | "paused" | "done" | "failed" | "cancelled";

interface Job {
  id: number;
  file: File;
  library: number;
  folder: string;
  status: Status;
  sent: number;
  error: string | null;
  duplicateOf: number | null;
}

interface UploadState {
  jobs: Job[];
  paused: boolean;
  parallel: number;
  speed: number;
  add: (files: File[], library: number, folder: string) => Promise<void>;
  update: (id: number, patch: Partial<Job>) => void;
  setPaused: (p: boolean) => void;
  setParallel: (n: number) => void;
  clearFinished: () => void;
}

let nextId = 1;
const controllers = new Map<number, AbortController>();
const samples: { t: number; bytes: number }[] = [];

export const useUploads = create<UploadState>((set, get) => ({
  jobs: [],
  paused: false,
  parallel: Number(localStorage.getItem("gallery-upload-parallel") ?? 2),
  speed: 0,
  add: async (files, library, folder) => {
    const fresh: Job[] = files.filter((f) => ACCEPT.test(f.name)).map((file) => {
      const rel = (file as File & { webkitRelativePath?: string }).webkitRelativePath ?? "";
      const sub = rel.includes("/") ? rel.slice(0, rel.lastIndexOf("/")) : "";
      return { id: nextId++, file, library, folder: [folder, sub].filter(Boolean).join("/"), status: "checking", sent: 0, error: null, duplicateOf: null };
    });
    set({ jobs: [...get().jobs, ...fresh] });
    for (let i = 0; i < fresh.length; i += 1000) {
      const part = fresh.slice(i, i + 1000);
      try {
        const found = await api<(number | null)[]>(`${G}/upload/check`, { method: "POST", body: { files: part.map((j) => ({ name: j.file.name, size: j.file.size })) } });
        part.forEach((j, k) => get().update(j.id, found[k] ? { status: "duplicate", duplicateOf: found[k] } : { status: "waiting" }));
      } catch {
        part.forEach((j) => get().update(j.id, { status: "waiting" }));
      }
    }
    pump();
  },
  update: (id, patch) => set({ jobs: get().jobs.map((j) => (j.id === id ? { ...j, ...patch } : j)) }),
  setPaused: (p) => {
    set({ paused: p });
    if (p) {
      for (const [id, c] of controllers) {
        c.abort();
        get().update(id, { status: "paused" });
      }
    } else {
      set({ jobs: get().jobs.map((j) => (j.status === "paused" ? { ...j, status: "waiting" } : j)) });
      pump();
    }
  },
  setParallel: (n) => {
    localStorage.setItem("gallery-upload-parallel", String(n));
    set({ parallel: n });
    pump();
  },
  clearFinished: () => set({ jobs: get().jobs.filter((j) => !["done", "cancelled", "duplicate"].includes(j.status)) }),
}));

function noteBytes(n: number) {
  const now = performance.now();
  samples.push({ t: now, bytes: n });
  while (samples[0] && now - samples[0].t > 5000) samples.shift();
  const total = samples.reduce((s, x) => s + x.bytes, 0);
  const span = Math.max(1, now - (samples[0]?.t ?? now)) / 1000;
  useUploads.setState({ speed: total / Math.max(span, 1) });
}

function url(job: Job, extra: Record<string, string | number>) {
  const p = new URLSearchParams({ folder: job.folder, name: job.file.name, ...Object.fromEntries(Object.entries(extra).map(([k, v]) => [k, String(v)])) });
  return `/api${G}/libraries/${job.library}/upload?${p}`;
}

async function run(job: Job) {
  const { update } = useUploads.getState();
  const control = new AbortController();
  controllers.set(job.id, control);
  update(job.id, { status: "uploading", error: null });
  try {
    // Resume where the server left off.
    const status = await fetch(url(job, {}), { credentials: "same-origin", signal: control.signal }).then((r) => (r.ok ? r.json() : { received: 0 })) as { received: number };
    let offset = status.received ?? 0;
    while (offset < job.file.size || job.file.size === 0) {
      const chunk = job.file.slice(offset, offset + CHUNK);
      const r = await fetch(url(job, { offset, total: job.file.size, lastModified: job.file.lastModified }), { method: "PUT", body: chunk, credentials: "same-origin", signal: control.signal });
      if (r.status === 409) {
        const again = await fetch(url(job, {}), { credentials: "same-origin" }).then((x) => x.json()) as { received: number };
        offset = again.received;
        continue;
      }
      if (!r.ok) {
        const body = await r.json().catch(() => ({})) as { error?: string };
        throw new Error(body.error ?? `upload failed (${r.status})`);
      }
      const res = await r.json() as { received: number; done: boolean };
      noteBytes(res.received - offset);
      offset = res.received;
      update(job.id, { sent: offset });
      if (res.done) break;
    }
    update(job.id, { status: "done", sent: job.file.size });
  } catch (e) {
    if (control.signal.aborted) {
      const current = useUploads.getState().jobs.find((j) => j.id === job.id);
      if (current?.status === "uploading") update(job.id, { status: "paused" });
    } else {
      update(job.id, { status: "failed", error: errorMessage(e) });
    }
  } finally {
    controllers.delete(job.id);
    pump();
  }
}

let rescanTimer = 0;
function pump() {
  const s = useUploads.getState();
  if (s.paused) return;
  const active = s.jobs.filter((j) => j.status === "uploading").length;
  const waiting = s.jobs.filter((j) => j.status === "waiting");
  for (const job of waiting.slice(0, Math.max(0, s.parallel - active))) void run(job);
  // When everything has finished, index the libraries right away.
  if (!s.jobs.some((j) => ["waiting", "uploading", "checking"].includes(j.status)) && s.jobs.some((j) => j.status === "done")) {
    window.clearTimeout(rescanTimer);
    rescanTimer = window.setTimeout(() => {
      for (const lib of new Set(s.jobs.filter((j) => j.status === "done").map((j) => j.library))) {
        void api(`/v1/media/gallery/libraries/${lib}/scan`, { method: "POST" }).catch(() => {});
      }
    }, 800);
  }
}

export function cancelUpload(id: number) {
  controllers.get(id)?.abort();
  useUploads.getState().update(id, { status: "cancelled" });
}

interface Library { id: number; name: string; path: string; manageable: boolean }

export function UploadDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { jobs, paused, parallel, speed, add, setPaused, setParallel, clearFinished, update } = useUploads();
  const [libraries, setLibraries] = useState<Library[] | null>(null);
  const [library, setLibrary] = useState<number | null>(null);
  const [folder, setFolder] = useState("");
  const [over, setOver] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const files = useRef<HTMLInputElement>(null);
  const dirs = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    void api<Library[]>("/v1/media/gallery/libraries").then((l) => {
      const own = l.filter((x) => x.manageable);
      setLibraries(own);
      setLibrary((cur) => cur ?? own[0]?.id ?? null);
    }, (e: unknown) => setError(errorMessage(e)));
  }, [open]);

  const accept = (list: FileList | File[] | null) => {
    if (!list || library === null) return;
    const arr = [...list];
    const skipped = arr.filter((f) => !ACCEPT.test(f.name)).length;
    setError(skipped ? `${skipped} file${skipped === 1 ? " is" : "s are"} not a photo or video and ${skipped === 1 ? "was" : "were"} skipped.` : null);
    void add(arr, library, folder.trim().replace(/^\/+|\/+$/g, ""));
  };

  const totalBytes = jobs.filter((j) => !["duplicate", "cancelled"].includes(j.status)).reduce((s, j) => s + j.file.size, 0);
  const sentBytes = jobs.filter((j) => !["duplicate", "cancelled"].includes(j.status)).reduce((s, j) => s + j.sent, 0);
  const left = Math.max(0, totalBytes - sentBytes);
  const eta = speed > 0 ? Math.round(left / speed) : null;
  const counts = (st: Status) => jobs.filter((j) => j.status === st).length;

  return (
    <Modal open={open} onClose={onClose} title="Upload photos and videos" subtitle="Uploads continue if you close this window. Interrupted files resume where they stopped." width={680}>
      {libraries?.length === 0 && <Notice tone="info">Add a library you own first (Libraries in the sidebar). Uploads go into its folder.</Notice>}
      {error && <Notice tone="warn">{error}</Notice>}
      {libraries && libraries.length > 0 && (
        <>
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="field">Library
              <select value={library ?? ""} onChange={(e) => setLibrary(Number(e.target.value))}>{libraries.map((l) => <option key={l.id} value={l.id}>{l.name} · {l.path}</option>)}</select>
            </label>
            <label className="field">Into folder (optional)
              <input value={folder} onChange={(e) => setFolder(e.target.value)} placeholder="e.g. Phone 2024" maxLength={200} />
            </label>
          </div>
          <div
            onDragOver={(e) => { e.preventDefault(); setOver(true); }}
            onDragLeave={() => setOver(false)}
            onDrop={(e) => { e.preventDefault(); setOver(false); accept(e.dataTransfer.files); }}
            className={`mt-4 grid place-items-center rounded-[24px] border-2 border-dashed px-6 py-9 text-center transition-colors ${over ? "border-ink bg-[var(--surface-2)]" : "border-line"}`}>
            <span className="grid size-12 place-items-center rounded-2xl bg-ink text-white"><Icon name="upload" size={22} /></span>
            <p className="mt-3 text-[15px] font-semibold text-ink">Drop photos and videos here</p>
            <p className="text-xs text-muted">Originals are kept as they are, with their own dates. Files already in Gallery are skipped.</p>
            <div className="mt-4 flex flex-wrap justify-center gap-2">
              <button type="button" className="btn btn-primary" onClick={() => files.current?.click()}><Icon name="image" size={16} /> Choose files</button>
              <button type="button" className="btn btn-secondary" onClick={() => dirs.current?.click()}><Icon name="folder" size={16} /> Choose a folder</button>
            </div>
            <input ref={files} type="file" multiple accept="image/*,video/*,.heic,.heif,.dng,.cr2,.cr3,.nef,.arw,.orf,.rw2,.raf,.mkv" hidden onChange={(e) => { accept(e.target.files); e.target.value = ""; }} />
            <input ref={dirs} type="file" multiple hidden {...{ webkitdirectory: "", directory: "" }} onChange={(e) => { accept(e.target.files); e.target.value = ""; }} />
          </div>
        </>
      )}
      {jobs.length > 0 && (
        <div className="mt-5">
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
            <span className="font-semibold text-ink">{counts("done")} of {jobs.length - counts("duplicate") - counts("cancelled")} uploaded</span>
            {counts("duplicate") > 0 && <span>· {counts("duplicate")} already in Gallery</span>}
            {counts("failed") > 0 && <span className="text-rose">· {counts("failed")} failed</span>}
            {speed > 0 && counts("uploading") > 0 && <span>· {formatBytes(speed)}/s{eta !== null ? ` · about ${eta > 90 ? `${Math.round(eta / 60)} min` : `${eta} s`} left` : ""}</span>}
            <span className="flex-1" />
            <label className="flex items-center gap-1.5">At once
              <select value={parallel} onChange={(e) => setParallel(Number(e.target.value))} className="rounded-lg border border-line bg-surface px-1.5 py-0.5">{[1, 2, 3, 4].map((n) => <option key={n}>{n}</option>)}</select>
            </label>
            <button type="button" className="btn btn-secondary" onClick={() => setPaused(!paused)}><Icon name={paused ? "play" : "pause"} size={14} /> {paused ? "Resume" : "Pause"}</button>
            <button type="button" className="btn btn-secondary" onClick={clearFinished}>Clear finished</button>
          </div>
          <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-[var(--surface-3)]"><div className="h-full rounded-full bg-ink transition-[width]" style={{ width: `${totalBytes ? (sentBytes / totalBytes) * 100 : 0}%` }} /></div>
          <ul className="mt-3 max-h-64 divide-y divide-line overflow-y-auto">
            {jobs.slice(-300).reverse().map((j) => (
              <li key={j.id} className="flex items-center gap-3 py-2 text-[13px]">
                <Icon name={j.status === "done" ? "checkCircle" : j.status === "failed" ? "alert" : j.status === "duplicate" ? "copy" : "image"} size={16} className={j.status === "failed" ? "text-rose" : j.status === "done" ? "text-green" : "text-muted"} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-ink">{j.folder ? `${j.folder}/` : ""}{j.file.name}</span>
                  <span className="text-xs text-muted">
                    {j.status === "uploading" && `${Math.round((j.sent / Math.max(1, j.file.size)) * 100)}% of ${formatBytes(j.file.size)}`}
                    {j.status === "waiting" && `Waiting · ${formatBytes(j.file.size)}`}
                    {j.status === "checking" && "Checking…"}
                    {j.status === "paused" && `Paused at ${Math.round((j.sent / Math.max(1, j.file.size)) * 100)}%`}
                    {j.status === "done" && "Uploaded"}
                    {j.status === "duplicate" && "Already in Gallery, skipped"}
                    {j.status === "failed" && <span className="text-rose">{j.error}</span>}
                    {j.status === "cancelled" && "Cancelled"}
                  </span>
                </span>
                {j.status === "duplicate" && <button type="button" className="text-xs underline" onClick={() => { update(j.id, { status: "waiting" }); pump(); }}>Upload anyway</button>}
                {j.status === "failed" && <button type="button" className="text-xs underline" onClick={() => { update(j.id, { status: "waiting" }); pump(); }}>Retry</button>}
                {["waiting", "uploading", "paused"].includes(j.status) && <button type="button" aria-label={`Cancel ${j.file.name}`} onClick={() => cancelUpload(j.id)} className="grid size-7 place-items-center rounded-full text-muted hover:bg-[var(--surface-2)]"><Icon name="close" size={14} /></button>}
              </li>
            ))}
          </ul>
        </div>
      )}
    </Modal>
  );
}

/** Small progress pill shown while uploads run with the dialog closed. */
export function UploadPill({ onOpen }: { onOpen: () => void }) {
  const jobs = useUploads((s) => s.jobs);
  const active = jobs.filter((j) => ["waiting", "uploading", "checking", "paused"].includes(j.status));
  if (!active.length) return null;
  const total = jobs.filter((j) => !["duplicate", "cancelled"].includes(j.status));
  const done = total.filter((j) => j.status === "done").length;
  return (
    <button type="button" onClick={onOpen} className="fixed right-5 bottom-24 z-40 flex items-center gap-2 rounded-full bg-ink px-4 py-2.5 text-[13px] font-semibold text-white shadow-xl sm:bottom-6">
      <Icon name="upload" size={15} /> Uploading {done} of {total.length}
    </button>
  );
}

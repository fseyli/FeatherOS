import { AnimatePresence, motion } from "framer-motion";
import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type FormEvent } from "react";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { IconSpot } from "../components/Illustrations";
import { ConfirmDialog, EmptyState, Modal, Notice, type ConfirmRequest } from "../components/ui";
import { toast } from "../components/Toast";
import { api, ApiError, errorMessage } from "../lib/api";
import { formatBytes } from "../lib/format";
import { nativeApps } from "../lib/nativeApps";
import { filesHref, href, useRouteRest } from "../lib/router";
import type { FileEntry, Listing, MediaProbe } from "../lib/types";
import { useAuth } from "../store/auth";
import { RecycleBinModal, ShareLinksModal, SnapshotVersionsModal } from "./files/FileExtrasModals";

const CHUNK = 8 * 1024 * 1024;

type View = "list" | "grid";
type Sort = "name" | "modified" | "size";

function kindOf(e: FileEntry): { icon: IconName; tone: string; label: string } {
  if (e.kind === "dir") return { icon: "files", tone: "bg-teal-soft text-teal", label: "Folder" };
  const mime = e.mime ?? "";
  const lower = e.name.toLowerCase();
  if (mime.startsWith("video/") || /\.(mkv|avi|m2ts|ts|wmv|flv)$/.test(lower)) return { icon: "play", tone: "bg-amber-soft text-amber-ink", label: "Video" };
  if (mime.startsWith("image/")) return { icon: "photos", tone: "bg-rose-soft text-rose", label: "Image" };
  if (mime.startsWith("audio/")) return { icon: "music", tone: "bg-violet-soft text-violet", label: "Audio" };
  if (/\.(zip|tar|tgz|gz|7z|rar|xz)$/.test(lower)) return { icon: "box", tone: "bg-violet-soft text-violet", label: "Archive" };
  if (mime.startsWith("text/") || /\.(md|json|ya?ml|toml|conf|log|ini|sh|env)$/.test(lower)) return { icon: "doc", tone: "bg-blue-soft text-blue", label: "Text" };
  return { icon: "doc", tone: "bg-slate-soft text-body", label: "File" };
}

const isVideo = (e: FileEntry) => kindOf(e).label === "Video";
const isAudio = (e: FileEntry) => kindOf(e).label === "Audio";
const isImage = (e: FileEntry) => (e.mime ?? "").startsWith("image/");
const isText = (e: FileEntry) => kindOf(e).label === "Text";
const isArchive = (e: FileEntry) => /\.(zip|tar|tgz|tar\.gz)$/i.test(e.name);

function fileUrl(path: string, inline = false) {
  return `/api/files/download?path=${encodeURIComponent(path)}${inline ? "&inline=true" : ""}`;
}

function when(seconds: number): string {
  const d = new Date(seconds * 1000);
  const today = new Date();
  if (d.toDateString() === today.toDateString()) return `Today, ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}`;
  return d.toLocaleDateString([], { year: d.getFullYear() === today.getFullYear() ? undefined : "numeric", month: "short", day: "numeric" });
}

// ---------------------------------------------------------------------------
// Uploads
// ---------------------------------------------------------------------------

interface Upload {
  id: string;
  name: string;
  folder: string;
  size: number;
  sent: number;
  state: "queued" | "uploading" | "done" | "error";
  error?: string;
}

function useUploads(onFinished: () => void) {
  const [uploads, setUploads] = useState<Upload[]>([]);
  const files = useRef(new Map<string, File>());
  const running = useRef(false);

  const patch = (id: string, change: Partial<Upload>) => setUploads((list) => list.map((u) => (u.id === id ? { ...u, ...change } : u)));

  const pump = useCallback(async () => {
    if (running.current) return;
    running.current = true;
    try {
      for (;;) {
        const next = await new Promise<Upload | undefined>((resolve) => setUploads((list) => (resolve(list.find((u) => u.state === "queued")), list)));
        if (!next) break;
        const file = files.current.get(next.id)!;
        patch(next.id, { state: "uploading" });
        try {
          const q = `path=${encodeURIComponent(next.folder)}&name=${encodeURIComponent(next.name)}`;
          // Resume where a previous attempt stopped.
          let offset = (await api<{ received: number }>(`/files/upload?${q}`)).received;
          if (offset > file.size) offset = 0;
          while (offset < file.size || file.size === 0) {
            const chunk = file.slice(offset, offset + CHUNK);
            const res = await fetch(`/api/files/upload?${q}&offset=${offset}&total=${file.size}`, {
              method: "PUT",
              credentials: "same-origin",
              headers: { "Content-Type": "application/octet-stream" },
              body: chunk,
            });
            const data = (await res.json()) as { received?: number; done?: boolean; error?: string };
            if (!res.ok) throw new ApiError(res.status, data.error ?? res.statusText);
            offset = data.received ?? offset + chunk.size;
            patch(next.id, { sent: offset });
            if (data.done) break;
          }
          patch(next.id, { state: "done", sent: file.size });
          files.current.delete(next.id);
          onFinished();
        } catch (err) {
          patch(next.id, { state: "error", error: errorMessage(err) });
        }
      }
    } finally {
      running.current = false;
    }
  }, [onFinished]);

  const add = (list: FileList | File[], folder: string) => {
    const added = [...list].map((file) => {
      const id = `${Date.now()}-${Math.random().toString(36).slice(2)}`;
      files.current.set(id, file);
      return { id, name: file.name, folder, size: file.size, sent: 0, state: "queued" as const };
    });
    setUploads((prev) => [...prev.filter((u) => u.state !== "done"), ...added]);
    void pump();
  };

  const retry = (id: string) => {
    if (!files.current.has(id)) return;
    patch(id, { state: "queued", error: undefined });
    void pump();
  };

  const clear = () => setUploads((list) => list.filter((u) => u.state === "uploading" || u.state === "queued"));

  return { uploads, add, retry, clear };
}

function UploadPanel({ uploads, retry, clear }: { uploads: Upload[]; retry: (id: string) => void; clear: () => void }) {
  if (uploads.length === 0) return null;
  const active = uploads.filter((u) => u.state === "uploading" || u.state === "queued");
  const total = uploads.reduce((s, u) => s + u.size, 0);
  const sent = uploads.reduce((s, u) => s + u.sent, 0);
  return (
    <div className="mt-3 rounded-2xl border border-line-soft bg-subtle p-3">
      <div className="flex items-center justify-between text-[13px] font-semibold">
        <span>{active.length ? `Uploading ${active.length} file${active.length === 1 ? "" : "s"}` : "Uploads finished"}</span>
        {active.length === 0 ? (
          <button type="button" className="text-xs font-medium text-teal" onClick={clear}>
            Clear
          </button>
        ) : (
          <span className="text-xs text-muted">{total ? Math.round((sent / total) * 100) : 100}%</span>
        )}
      </div>
      <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-line">
        <div className="h-full rounded-full bg-[linear-gradient(90deg,var(--color-teal),#3FA79B,var(--color-teal))] bg-[length:200%_100%] transition-[width] duration-300" style={{ width: `${total ? (sent / total) * 100 : 100}%` }} />
      </div>
      <ul className="mt-2 flex max-h-40 flex-col gap-1 overflow-auto">
        {uploads.map((u) => (
          <li key={u.id} className="flex items-center gap-2 text-xs">
            <span className={`size-1.5 flex-none rounded-full ${u.state === "done" ? "bg-green" : u.state === "error" ? "bg-rose" : "bg-blue"}`} />
            <span className="min-w-0 flex-1 truncate" title={u.error ?? u.name}>
              {u.name}
            </span>
            {u.state === "error" ? (
              <button type="button" className="font-semibold text-rose" onClick={() => retry(u.id)}>
                Retry
              </button>
            ) : (
              <span className="text-muted">{u.state === "done" ? formatBytes(u.size) : `${u.size ? Math.round((u.sent / u.size) * 100) : 0}%`}</span>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

function NameDialog({ request, onClose }: { request: { title: string; label: string; initial: string; submit: (name: string) => Promise<unknown> } | null; onClose: () => void }) {
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setValue(request?.initial ?? "");
    setError(null);
  }, [request]);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!request) return;
    try {
      await request.submit(value.trim());
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <Modal open={request !== null} onClose={onClose} width={460} title={request?.title} footer={<button type="submit" form="name-form" className="btn">Save</button>}>
      <form id="name-form" onSubmit={submit} className="flex flex-col gap-3">
        <label className="field">
          {request?.label}
          <input autoFocus required maxLength={255} value={value} onChange={(e) => setValue(e.target.value)} onFocus={(e) => e.target.setSelectionRange(0, e.target.value.lastIndexOf(".") > 0 ? e.target.value.lastIndexOf(".") : e.target.value.length)} />
        </label>
        {error && <Notice tone="error">{error}</Notice>}
      </form>
    </Modal>
  );
}

function FolderPicker({ request, onClose }: { request: { copy: boolean; paths: string[]; done: () => void } | null; onClose: () => void }) {
  const [dir, setDir] = useState("/");
  const [listing, setListing] = useState<Listing | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!request) return;
    api<Listing>(`/files/list?path=${encodeURIComponent(dir)}`).then(setListing, (e: unknown) => setError(errorMessage(e)));
  }, [dir, request]);
  useEffect(() => {
    if (request) {
      setDir("/");
      setError(null);
    }
  }, [request]);

  const go = async () => {
    if (!request) return;
    try {
      await api("/files/transfer", { body: { paths: request.paths, destination: dir, copy: request.copy } });
      request.done();
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const folders = listing?.entries.filter((e) => e.kind === "dir") ?? [];
  return (
    <Modal
      open={request !== null}
      onClose={onClose}
      width={520}
      title={`${request?.copy ? "Copy" : "Move"} ${request?.paths.length ?? 0} item${request?.paths.length === 1 ? "" : "s"}`}
      subtitle={`To ${dir}`}
      footer={
        <button type="button" className="btn" onClick={() => void go()}>
          {request?.copy ? "Copy here" : "Move here"}
        </button>
      }
    >
      <div className="flex flex-col gap-2">
        {listing?.parent && (
          <button type="button" className="menu-item" onClick={() => setDir(listing.parent!)}>
            <Icon name="arrowUp" size={16} /> Up one level
          </button>
        )}
        {folders.map((f) => (
          <button key={f.path} type="button" className="menu-item" disabled={request?.paths.includes(f.path)} onClick={() => setDir(f.path)}>
            <Icon name="files" size={16} /> {f.name}
          </button>
        ))}
        {folders.length === 0 && <p className="py-4 text-center text-[13px] text-muted">No folders here.</p>}
        {error && <Notice tone="error">{error}</Notice>}
      </div>
    </Modal>
  );
}

function PermissionsDialog({ entry, onClose, onSaved }: { entry: FileEntry | null; onClose: () => void; onSaved: () => void }) {
  const [mode, setMode] = useState("755");
  const [recursive, setRecursive] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setMode(entry?.mode ?? "755");
    setRecursive(false);
    setError(null);
  }, [entry]);
  const bits = (digit: number) => ({ r: (digit & 4) > 0, w: (digit & 2) > 0, x: (digit & 1) > 0 });
  const digits = mode.padStart(3, "0").split("").map(Number);
  const toggle = (who: number, bit: number) => {
    const next = [...digits];
    next[who] = (next[who] ?? 0) ^ bit;
    setMode(next.join(""));
  };
  const save = async () => {
    if (!entry) return;
    try {
      await api("/files/chmod", { body: { path: entry.path, mode, recursive } });
      onSaved();
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <Modal open={entry !== null} onClose={onClose} width={480} title="Permissions" subtitle={entry?.path} footer={<button type="button" className="btn" onClick={() => void save()}>Apply</button>}>
      <div className="flex flex-col gap-4">
        <table className="w-full text-[13px]">
          <thead>
            <tr className="text-left text-xs text-muted">
              <th className="py-2 font-medium" />
              <th className="py-2 font-medium">Read</th>
              <th className="py-2 font-medium">Write</th>
              <th className="py-2 font-medium">{entry?.kind === "dir" ? "Open" : "Run"}</th>
            </tr>
          </thead>
          <tbody>
            {["Owner", "Group", "Everyone"].map((who, i) => {
              const b = bits(digits[i] ?? 0);
              return (
                <tr key={who} className="border-t border-line-soft">
                  <td className="py-2.5 font-medium">{who}</td>
                  {([4, 2, 1] as const).map((bit) => (
                    <td key={bit} className="py-2.5">
                      <input type="checkbox" className="size-4 accent-teal" checked={bit === 4 ? b.r : bit === 2 ? b.w : b.x} onChange={() => toggle(i, bit)} aria-label={`${who} ${bit}`} />
                    </td>
                  ))}
                </tr>
              );
            })}
          </tbody>
        </table>
        <div className="flex items-center justify-between rounded-xl bg-subtle px-3 py-2 font-mono text-sm">
          <span className="text-muted">Octal</span>
          <span className="font-semibold">{mode}</span>
        </div>
        {entry?.kind === "dir" && (
          <label className="flex items-center gap-2 text-[13px]">
            <input type="checkbox" className="size-4 accent-teal" checked={recursive} onChange={(e) => setRecursive(e.target.checked)} />
            Apply to everything inside
          </label>
        )}
        {error && <Notice tone="error">{error}</Notice>}
      </div>
    </Modal>
  );
}

function VideoPlayer({ entry, onClose }: { entry: FileEntry | null; onClose: () => void }) {
  const [probe, setProbe] = useState<MediaProbe | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [start, setStart] = useState(0);
  const [position, setPosition] = useState(0);
  useEffect(() => {
    setProbe(null);
    setError(null);
    setStart(0);
    setPosition(0);
    if (!entry) return;
    api<MediaProbe>(`/files/probe?path=${encodeURIComponent(entry.path)}`).then(setProbe, (e: unknown) => {
      // Without ffprobe, try playing the file directly.
      setProbe({ duration: null, container: null, videoCodec: null, audioCodec: null, width: null, height: null, directPlay: true });
      setError(errorMessage(e));
    });
  }, [entry]);

  const transcoding = probe ? !probe.directPlay : false;
  const src = !entry || !probe ? undefined : transcoding ? `/api/files/stream?path=${encodeURIComponent(entry.path)}&start=${start}` : fileUrl(entry.path, true);
  const fmt = (s: number) => `${Math.floor(s / 3600) ? `${Math.floor(s / 3600)}:` : ""}${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

  return (
    <Modal open={entry !== null} onClose={onClose} width={1040} title={entry?.name} subtitle={probe ? [probe.videoCodec, probe.audioCodec, probe.width && `${probe.width}×${probe.height}`, transcoding && "converted for your browser"].filter(Boolean).join(" · ") : "Preparing…"}>
      <div className="flex flex-col gap-3">
        {src && (
          <video
            key={src}
            src={src}
            controls
            autoPlay
            className="aspect-video w-full rounded-2xl bg-black"
            onTimeUpdate={(e) => setPosition(start + e.currentTarget.currentTime)}
            onError={() => setError("This video could not be played. If ffmpeg is installed on the server, Feather converts unsupported formats automatically.")}
          />
        )}
        {transcoding && probe?.duration && (
          <div className="flex items-center gap-3 text-xs text-muted">
            <span className="w-14 text-right font-mono">{fmt(position)}</span>
            <input
              type="range"
              min={0}
              max={Math.floor(probe.duration)}
              value={Math.floor(position)}
              onChange={(e) => setPosition(Number(e.target.value))}
              onMouseUp={(e) => setStart(Number(e.currentTarget.value))}
              onKeyUp={(e) => setStart(Number(e.currentTarget.value))}
              onTouchEnd={(e) => setStart(Number(e.currentTarget.value))}
              className="flex-1 accent-teal"
              aria-label="Seek"
            />
            <span className="w-14 font-mono">{fmt(probe.duration)}</span>
          </div>
        )}
        {error && <Notice tone="warn">{error}</Notice>}
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Details panel
// ---------------------------------------------------------------------------

function TextPreview({ path }: { path: string }) {
  const [text, setText] = useState<string | null>(null);
  useEffect(() => {
    setText(null);
    fetch(fileUrl(path, true), { headers: { Range: "bytes=0-32767" }, credentials: "same-origin" })
      .then((r) => r.text())
      .then(setText)
      .catch(() => setText(""));
  }, [path]);
  return <pre className="h-44 overflow-auto rounded-2xl bg-subtle p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap">{text ?? "Loading…"}</pre>;
}

function Details({ entry, onPlay }: { entry: FileEntry; onPlay: () => void }) {
  const kind = kindOf(entry);
  return (
    <div className="flex flex-col gap-3">
      {isImage(entry) ? (
        <img src={fileUrl(entry.path, true)} alt="" className="h-44 w-full rounded-2xl bg-subtle object-contain" />
      ) : isVideo(entry) ? (
        <button type="button" onClick={onPlay} className="group relative flex h-44 items-center justify-center overflow-hidden rounded-2xl bg-[#22252C]">
          <span className="flex size-14 items-center justify-center rounded-full bg-white/90 text-ink transition-transform duration-300 ease-(--ease-feather) group-hover:scale-110">
            <svg width="22" height="22" viewBox="0 0 24 24" aria-hidden="true">
              <path d="M8 5v14l11-7z" fill="currentColor" />
            </svg>
          </span>
          <span className="sr-only">Play {entry.name}</span>
        </button>
      ) : isAudio(entry) ? (
        <audio src={fileUrl(entry.path, true)} controls className="w-full" />
      ) : isText(entry) && entry.size < 5_000_000 ? (
        <TextPreview path={entry.path} />
      ) : (
        <div className={`flex h-32 items-center justify-center rounded-2xl ${kind.tone}`}>
          <Icon name={kind.icon} size={40} />
        </div>
      )}
      <div>
        <h3 className="font-display text-base font-bold break-all">{entry.name}</h3>
        <span className={`chip mt-1.5 ${kind.tone}`}>{kind.label}</span>
      </div>
      <dl className="text-[13px]">
        {[
          ["Size", entry.kind === "dir" ? "—" : formatBytes(entry.size, 2)],
          ["Location", entry.path.slice(0, entry.path.lastIndexOf("/")) || "/"],
          ["Modified", new Date(entry.modified * 1000).toLocaleString()],
          ["Permissions", entry.mode ?? "—"],
        ].map(([k, v]) => (
          <div key={k} className="flex justify-between gap-3 border-t border-line-soft py-2 first:border-t-0">
            <dt className="text-muted">{k}</dt>
            <dd className="text-right font-semibold break-all">{v}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

/** Icon and tint for the well-known /DATA folders. */
function locationLook(name: string): { icon: IconName; tone: string } {
  const n = name.toLowerCase();
  const icon: IconName =
    n === "appdata" ? "box" : n.startsWith("backup") ? "archive" : n.startsWith("doc") ? "doc" : n.startsWith("download") ? "download"
    : n === "gallery" || n.startsWith("photo") || n.startsWith("picture") ? "image" : n === "inbox" ? "inbox"
    : n === "media" || n.startsWith("movie") || n.startsWith("video") ? "film" : n.startsWith("music") ? "music" : "folder";
  const tones = ["bg-lav text-lav-ink", "bg-sage text-sage-ink", "bg-sky text-sky-ink", "bg-sand text-sand-ink", "bg-rosetint text-rosetint-ink"];
  let h = 0;
  for (const ch of n) h = (h * 31 + ch.charCodeAt(0)) | 0;
  return { icon, tone: tones[Math.abs(h) % tones.length]! };
}

export function Files() {
  const role = useAuth((s) => s.user?.role);
  const isAdmin = role === "admin";
  const path = useRouteRest();
  const [listing, setListing] = useState<Listing | null>(null);
  const [locations, setLocations] = useState<FileEntry[]>([]);
  const [bookmarks, setBookmarks] = useState<string[]>([]);
  const [bookmarkPending, setBookmarkPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [focus, setFocus] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [view, setView] = useState<View>(() => localStorage.getItem("feather.files.view") === "list" ? "list" : "grid");
  const [sort, setSort] = useState<Sort>("name");
  const [hidden, setHidden] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [nameDialog, setNameDialog] = useState<Parameters<typeof NameDialog>[0]["request"]>(null);
  const [picker, setPicker] = useState<Parameters<typeof FolderPicker>[0]["request"]>(null);
  const [perms, setPerms] = useState<FileEntry | null>(null);
  const [playing, setPlaying] = useState<FileEntry | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const [trashOpen, setTrashOpen] = useState(false);
  const [linksModal, setLinksModal] = useState<{ open: boolean; target: string | null }>({ open: false, target: null });
  const [snapsOpen, setSnapsOpen] = useState(false);
  const [previewFile, setPreviewFile] = useState<{ entry: FileEntry; text?: string } | null>(null);
  const uploadInput = useRef<HTMLInputElement>(null);
  const requestId = useRef(0);

  const load = useCallback(() => {
    const id = ++requestId.current;
    api<Listing>(`/files/list?path=${encodeURIComponent(path)}&hidden=${hidden}`).then(
      (l) => {
        if (id !== requestId.current) return;
        setListing(l);
        setError(null);
      },
      (e: unknown) => {
        if (id !== requestId.current) return;
        setListing(null);
        setError(errorMessage(e));
      },
    );
  }, [path, hidden]);

  useEffect(() => {
    setSelected([]);
    setFocus(null);
    setFilter("");
    load();
  }, [load]);
  useEffect(() => {
    api<Listing>("/files/list?path=/").then((l) => setLocations(l.entries.filter((e) => e.kind === "dir")), () => undefined);
    api<string[]>("/v1/files/bookmarks").then(setBookmarks, (error: unknown) => setError(errorMessage(error)));
  }, []);
  useEffect(() => {
    try {
      localStorage.setItem("feather.files.view", view);
    } catch {
      // Storage may be unavailable (private mode); the default view is fine.
    }
  }, [view]);

  const { uploads, add, retry, clear } = useUploads(load);

  const currentListing = listing?.path === path ? listing : null;
  const entries = useMemo(() => (currentListing?.entries ?? [])
    .filter((entry) => entry.name.toLowerCase().includes(filter.trim().toLowerCase()))
    .sort((a, b) => Number(b.kind === "dir") - Number(a.kind === "dir")
      || (sort === "modified" ? b.modified - a.modified : sort === "size" ? b.size - a.size : 0)
      || a.name.localeCompare(b.name, undefined, { numeric: true })), [currentListing, filter, sort]);
  const focused = entries.find((e) => e.path === focus) ?? null;
  const selectedEntries = entries.filter((e) => selected.includes(e.path));
  const crumbs = path.split("/").filter(Boolean);

  const open = (e: FileEntry) => {
    if (e.kind === "dir") location.hash = filesHref(e.path);
    else if (isVideo(e)) setPlaying(e);
    else if (isImage(e)) setPreviewFile({ entry: e });
    else if (isText(e) && e.size <= 512 * 1024) {
      fetch(fileUrl(e.path, true), { credentials: "same-origin" })
        .then((r) => {
          if (!r.ok) throw new Error("File preview is unavailable");
          return r.text();
        })
        .then((text) => setPreviewFile({ entry: e, text }))
        .catch(() => window.open(fileUrl(e.path, true), "_blank", "noopener"));
    } else window.open(fileUrl(e.path, true), "_blank", "noopener");
  };
  const toggle = (p: string) => setSelected((s) => (s.includes(p) ? s.filter((x) => x !== p) : [...s, p]));
  const act = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
      load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setDragging(false);
    if (isAdmin && e.dataTransfer.files.length) add(e.dataTransfer.files, path);
  };

  const changeBookmark = async (folder: string, saved: boolean) => {
    setBookmarkPending(true);
    try {
      await api("/v1/files/bookmarks", { method: "PUT", body: { path: folder, saved } });
      setBookmarks(await api<string[]>("/v1/files/bookmarks"));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBookmarkPending(false);
    }
  };

  const removeSelected = () =>
    setConfirm({
      title: `Delete ${selectedEntries.length} item${selectedEntries.length === 1 ? "" : "s"}?`,
      body: (
        <>
          {selectedEntries.slice(0, 5).map((e) => (
            <div key={e.path} className="truncate font-medium text-ink">
              {e.name}
            </div>
          ))}
          {selectedEntries.length > 5 && <div>and {selectedEntries.length - 5} more</div>}
          <p className="mt-2">This permanently deletes them, including everything inside folders. ZFS snapshots, if you have them, can still restore them.</p>
        </>
      ),
      confirmLabel: "Delete",
      danger: true,
      run: () => api("/files/delete", { body: { paths: selected } }).then(() => {
        setSelected([]);
        load();
      }),
    });

  // Files changed in the last 7 days in this folder, newest first (real listing data).
  const recent = useMemo(() => {
    const cutoff = Date.now() / 1000 - 7 * 86400;
    return [...entries].filter((e) => e.modified > cutoff).sort((a, b) => b.modified - a.modified).slice(0, 5);
  }, [entries]);
  const usedPct = currentListing?.total ? ((currentListing.total - currentListing.available) / currentListing.total) * 100 : 0;

  return (
    <div className="native-app-page">
      <section className="mt-8 mb-5 flex animate-enter flex-wrap items-center justify-between gap-4 [animation-delay:.1s]">
        <div className="min-w-0">
          <nav aria-label="Breadcrumb" className="flex flex-wrap items-center gap-1 text-xs text-muted">
            <a href={filesHref("/")} className="hover:text-ink">
              Files
            </a>
            {crumbs.slice(0, -1).map((c, i) => (
              <span key={i} className="flex items-center gap-1">
                <span aria-hidden="true">/</span>
                <a href={filesHref(`/${crumbs.slice(0, i + 1).join("/")}`)} className="hover:text-ink">
                  {c}
                </a>
              </span>
            ))}
          </nav>
          <div className="mt-1 flex items-center gap-2.5">
            <span className={`flex size-10 shrink-0 items-center justify-center rounded-xl ${nativeApps.files.tone}`}><Icon name={nativeApps.files.icon} size={21} /></span>
            <h1 className="truncate font-display text-3xl font-extrabold tracking-tight">{crumbs[crumbs.length - 1] ?? nativeApps.files.name}</h1>
            <HelpButton topic="files" showDirectory />
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <button type="button" className="btn btn-secondary" onClick={() => setSnapsOpen(true)}>
            <Icon name="clock" size={16} /> Versions
          </button>
          <button type="button" className="btn btn-secondary" onClick={() => setLinksModal({ open: true, target: null })}>
            <Icon name="external" size={16} /> Links
          </button>
          <button type="button" className="btn btn-secondary" onClick={() => setTrashOpen(true)}>
            <Icon name="trash" size={16} /> Trash
          </button>
          {isAdmin && (
            <>
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() =>
                  setNameDialog({ title: "New folder", label: "Folder name", initial: "New folder", submit: (name) => api("/files/mkdir", { body: { path, name } }).then(load) })
                }
              >
                <Icon name="plus" size={17} /> New folder
              </button>
              <button type="button" className="btn" onClick={() => uploadInput.current?.click()}>
                <Icon name="upload" size={17} /> Upload
              </button>
              <input ref={uploadInput} type="file" multiple hidden onChange={(e) => e.target.files && (add(e.target.files, path), (e.target.value = ""))} />
            </>
          )}
        </div>
      </section>

      <div className="grid items-start gap-4 lg:grid-cols-[230px_minmax(0,1fr)] xl:grid-cols-[240px_minmax(0,1fr)_300px]">
        <div className="grid animate-enter gap-4 [animation-delay:.14s] lg:row-span-2 xl:row-span-1">
        <aside className="card p-3!" aria-label="Locations">
          <div className="label px-2.5 pt-1.5 pb-2">Locations</div>
          <nav className="flex gap-1 overflow-x-auto lg:flex-col lg:overflow-visible" aria-label="Storage folders">
            <a href={filesHref("/")} className={`loc-link ${path === "/" ? "active" : ""}`}>
              <span className="loc-ic"><Icon name="folder" size={16} /></span> All files
            </a>
            {locations.map((l) => {
              const look = locationLook(l.name);
              return (
                <a key={l.path} href={filesHref(l.path)} className={`loc-link ${path === l.path || path.startsWith(`${l.path}/`) ? "active" : ""}`}>
                  <span className={`loc-ic ${look.tone}`}><Icon name={look.icon} size={16} /></span>
                  <span className="truncate">{l.name}</span>
                </a>
              );
            })}
          </nav>
          {bookmarks.length > 0 && (
            <div className="mt-2 flex items-center gap-2 overflow-x-auto border-t border-line-soft pt-2">
              <div className="shrink-0 px-2 py-1 text-xs font-semibold text-muted">Bookmarks</div>
              {bookmarks.map((folder) => (
                <div key={folder} className="flex shrink-0 items-center gap-1 rounded-xl bg-subtle">
                  <a href={filesHref(folder)} title={folder} className={`side-link min-w-0 flex-1 ${path === folder ? "active" : ""}`}>
                    <Icon name="bookmark" size={16} /> <span className="truncate">{folder.split("/").at(-1)}</span>
                  </a>
                  <button type="button" className="icon-btn size-8!" disabled={bookmarkPending} aria-label={`Remove bookmark for ${folder}`} onClick={() => void changeBookmark(folder, false)}><Icon name="close" size={14} /></button>
                </div>
              ))}
            </div>
          )}
          <UploadPanel uploads={uploads} retry={retry} clear={clear} />
        </aside>
          {currentListing && currentListing.total > 0 && (
            <div className="stat gap-3!">
              <div className="flex items-center justify-between text-[13px] text-on-panel-muted">
                <span>Free space</span>
                <span className="tabular">{formatBytes(currentListing.total)}</span>
              </div>
              <div className="stat-num">
                {formatBytes(currentListing.available).split(" ")[0]}
                <span className="stat-unit">{formatBytes(currentListing.available).split(" ")[1]}</span>
              </div>
              <div className="h-1.5 overflow-hidden rounded-full bg-white/15">
                <div className="bar-grow h-full rounded-full bg-white" style={{ width: `${usedPct}%` }} />
              </div>
              <div className="text-[12.5px] text-on-panel-muted">
                {formatBytes(currentListing.total - currentListing.available)} used · {Math.round(usedPct)}%
              </div>
            </div>
          )}
        </div>

        <section
          className={`card relative min-w-0 animate-enter p-3! transition-[box-shadow] [animation-delay:.18s] ${dragging ? "ring-2 ring-teal" : ""}`}
          onDragOver={(e) => {
            if (!isAdmin) return;
            e.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={onDrop}
        >
          <div className="flex flex-wrap items-center justify-between gap-2 px-1 pb-2">
            <div className="text-xs text-muted">
              {entries.length} item{entries.length === 1 ? "" : "s"}
              {selected.length > 0 && ` · ${selected.length} selected`}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <label className="flex h-8 items-center gap-2 rounded-full bg-subtle px-3 text-muted">
                <Icon name="search" size={15} />
                <input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Search folder" aria-label="Search folder" className="w-28 bg-transparent text-xs text-ink outline-none placeholder:text-muted" />
              </label>
              <select aria-label="Sort files" className="rounded-full bg-subtle px-2 py-1.5 text-xs" value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
                <option value="name">Name</option><option value="modified">Modified</option><option value="size">Size</option>
              </select>
              {path !== "/" && currentListing && (
                <button type="button" className="icon-btn size-8!" aria-pressed={bookmarks.includes(path)} aria-label={bookmarks.includes(path) ? "Remove folder bookmark" : "Bookmark folder"} disabled={bookmarkPending} onClick={() => void changeBookmark(path, !bookmarks.includes(path))}>
                  <Icon name="bookmark" size={16} className={bookmarks.includes(path) ? "text-teal" : ""} />
                </button>
              )}
              <label className="flex items-center gap-1.5 text-xs text-muted">
                <input type="checkbox" className="size-3.5 accent-teal" checked={hidden} onChange={(e) => setHidden(e.target.checked)} />
                Hidden files
              </label>
              <div className="seg">
                <button type="button" aria-pressed={view === "list"} aria-label="List view" onClick={() => setView("list")} className="px-2.5!">
                  <Icon name="list" size={16} />
                </button>
                <button type="button" aria-pressed={view === "grid"} aria-label="Grid view" onClick={() => setView("grid")} className="px-2.5!">
                  <Icon name="apps" size={16} />
                </button>
              </div>
            </div>
          </div>

          {error && (
            <div className="mb-2">
              <Notice tone="error">{error}</Notice>
            </div>
          )}

          {currentListing && entries.length === 0 && (
            <EmptyState icon="files" illustration={filter ? "noResults" : "emptyFolder"} title={filter ? "Nothing matches" : "This folder is empty"}>
              {isAdmin && !filter ? "Drop files here or use Upload." : undefined}
            </EmptyState>
          )}

          {view === "list" && entries.length > 0 && (
            <div role="table" aria-label="Files" className="overflow-x-auto">
              <div role="row" className="grid min-w-[560px] grid-cols-[28px_minmax(0,1fr)_90px_130px_36px] items-center gap-3 px-2.5 py-1.5 text-xs text-muted">
                <span role="columnheader">
                  <input type="checkbox" className="size-4 accent-teal" aria-label="Select all" checked={selected.length > 0 && selected.length === entries.length} onChange={(e) => setSelected(e.target.checked ? entries.map((x) => x.path) : [])} />
                </span>
                <span role="columnheader">Name</span>
                <span role="columnheader">Size</span>
                <span role="columnheader">Modified</span>
                <span />
              </div>
              {entries.map((e, i) => {
                const k = kindOf(e);
                const sel = selected.includes(e.path);
                return (
                  <div
                    key={e.path}
                    role="row"
                    style={{ animationDelay: `${Math.min(i, 15) * 0.015}s` }}
                    onClick={() => setFocus(e.path)}
                    onDoubleClick={() => open(e)}
                    className={`grid min-w-[560px] animate-enter cursor-default grid-cols-[28px_minmax(0,1fr)_90px_130px_36px] items-center gap-3 rounded-[14px] px-2.5 py-1.5 text-[13px] text-body transition-colors ${sel ? "bg-teal-soft/60" : focus === e.path ? "bg-subtle" : "hover:bg-subtle"}`}
                  >
                    <span role="cell" onClick={(ev) => ev.stopPropagation()}>
                      <input type="checkbox" className="size-4 accent-teal" aria-label={`Select ${e.name}`} checked={sel} onChange={() => toggle(e.path)} />
                    </span>
                    <button type="button" role="cell" onClick={() => open(e)} className="flex min-w-0 items-center gap-2.5 text-left font-semibold text-ink">
                      <span className={`flex size-8 flex-none items-center justify-center rounded-[12px] ${k.tone}`}>
                        <Icon name={k.icon} size={16} />
                      </span>
                      <span className="truncate hover:underline">{e.name}</span>
                    </button>
                    <span role="cell">{e.kind === "dir" ? "—" : formatBytes(e.size)}</span>
                    <span role="cell">{when(e.modified)}</span>
                    <span role="cell">
                      {e.kind === "file" && (
                        <a href={fileUrl(e.path)} className="icon-btn size-8!" aria-label={`Download ${e.name}`} onClick={(ev) => ev.stopPropagation()}>
                          <Icon name="download" size={15} />
                        </a>
                      )}
                    </span>
                  </div>
                );
              })}
            </div>
          )}

          {view === "grid" && entries.some((e) => e.kind === "dir") && (
            <div className="mb-2.5 grid grid-cols-[repeat(auto-fill,minmax(210px,1fr))] gap-2.5">
              {entries.filter((e) => e.kind === "dir").map((e, i) => {
                const look = locationLook(e.name);
                const sel = selected.includes(e.path);
                const active = focus === e.path || sel;
                return (
                  <div
                    key={e.path}
                    style={{ animationDelay: `${Math.min(i, 20) * 0.015}s` }}
                    onClick={() => setFocus(e.path)}
                    onDoubleClick={() => open(e)}
                    className={`group relative flex animate-enter cursor-default items-center gap-3 rounded-[20px] p-3 transition-colors ${active ? "bg-panel text-white" : "bg-subtle hover:bg-line-soft"}`}
                  >
                    <button type="button" onClick={() => open(e)} aria-label={`Open ${e.name}`} className={`flex size-12 flex-none items-center justify-center rounded-[14px] ${active ? "bg-white/12 text-white" : look.tone}`}>
                      <Icon name={look.icon} size={20} />
                    </button>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-[14.5px] font-semibold" title={e.name}>{e.name}</div>
                      <div className={`text-[12.5px] ${active ? "text-on-panel-muted" : "text-muted"}`}>{when(e.modified)}</div>
                    </div>
                    <input
                      type="checkbox"
                      className="size-4 accent-teal opacity-0 group-hover:opacity-100 checked:opacity-100"
                      aria-label={`Select ${e.name}`}
                      checked={sel}
                      onChange={() => toggle(e.path)}
                      onClick={(ev) => ev.stopPropagation()}
                    />
                  </div>
                );
              })}
            </div>
          )}

          {view === "grid" && entries.some((e) => e.kind !== "dir") && (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(132px,1fr))] gap-2.5">
              {entries.filter((e) => e.kind !== "dir").map((e, i) => {
                const k = kindOf(e);
                const sel = selected.includes(e.path);
                return (
                  <div
                    key={e.path}
                    style={{ animationDelay: `${Math.min(i, 20) * 0.015}s` }}
                    onClick={() => setFocus(e.path)}
                    onDoubleClick={() => open(e)}
                    className={`group relative flex animate-enter flex-col gap-2 rounded-2xl border p-2.5 transition-[transform,box-shadow,background] duration-300 ease-(--ease-feather) hover:-translate-y-0.5 hover:shadow-[var(--shadow-lift)] ${sel ? "border-teal bg-teal-soft/40" : "border-line-soft bg-subtle"}`}
                  >
                    <input type="checkbox" className="absolute top-3 left-3 z-10 size-4 accent-teal opacity-0 group-hover:opacity-100 checked:opacity-100" aria-label={`Select ${e.name}`} checked={sel} onChange={() => toggle(e.path)} onClick={(ev) => ev.stopPropagation()} />
                    <button type="button" onClick={() => open(e)} className={`flex aspect-[4/3] items-center justify-center overflow-hidden rounded-xl ${isImage(e) ? "bg-surface" : k.tone}`}>
                      {isImage(e) && e.size < 20_000_000 ? <img src={fileUrl(e.path, true)} alt="" loading="lazy" className="size-full object-cover" /> : <Icon name={k.icon} size={30} />}
                    </button>
                    <span className="truncate px-0.5 text-xs font-semibold" title={e.name}>
                      {e.name}
                    </span>
                  </div>
                );
              })}
            </div>
          )}

          {isAdmin && currentListing && (
            <div className="mt-3 flex items-center gap-3 rounded-[18px] border-[1.5px] border-dashed border-line px-4 py-3 text-[13.5px] text-muted">
              <Icon name="upload" size={17} className="text-ink" />
              <span className="min-w-0 flex-1 truncate">
                <b className="font-semibold text-ink">Drop files here</b> to upload to {crumbs[crumbs.length - 1] ?? "All files"}
              </span>
              <button type="button" className="btn btn-sm btn-soft" onClick={() => uploadInput.current?.click()}>
                Browse
              </button>
            </div>
          )}

          {recent.length > 0 && (
            <div className="mt-4">
              <div className="flex items-center justify-between px-1.5 pb-1.5">
                <h2 className="text-[15px] font-semibold">Recently changed</h2>
                <span className="text-[12.5px] text-muted">In this folder · last 7 days</span>
              </div>
              {recent.map((e) => {
                const k = kindOf(e);
                return (
                  <button
                    key={e.path}
                    type="button"
                    onClick={() => setFocus(e.path)}
                    onDoubleClick={() => open(e)}
                    className="grid w-full grid-cols-[32px_minmax(0,1fr)_auto] items-center gap-3 border-t border-line px-1.5 py-2.5 text-left text-[13.5px] hover:bg-subtle sm:grid-cols-[32px_minmax(0,1fr)_minmax(0,1fr)_auto]"
                  >
                    <span className={`flex size-8 items-center justify-center rounded-[10px] ${k.tone}`}>
                      <Icon name={k.icon} size={15} />
                    </span>
                    <span className="truncate font-semibold">{e.name}</span>
                    <span className="hidden truncate font-mono text-[12.5px] text-muted sm:block">/DATA{e.path}</span>
                    <span className="text-[12.5px] text-muted">{when(e.modified)}</span>
                  </button>
                );
              })}
            </div>
          )}

          {dragging && (
            <div className="pointer-events-none absolute inset-2 flex items-center justify-center rounded-2xl border-2 border-dashed border-teal bg-teal-soft/70 text-sm font-semibold text-teal">
              Drop to upload to {crumbs[crumbs.length - 1] ?? "Files"}
            </div>
          )}
        </section>

        <aside className="grid animate-enter gap-3 [animation-delay:.22s] lg:col-start-2 xl:col-start-3" aria-label="Details">
          {path !== "/" && currentListing && role !== "viewer" && !path.split("/").some((segment) => segment.startsWith(".")) && (
            <div className="card p-3!">
              <h2 className="px-2 pb-1 text-sm font-semibold">Use folder as a library</h2>
              {([nativeApps.gallery, nativeApps.movies, nativeApps.music] as const).map((app) => (
                <a key={app.id} href={href(app.id, path)} className="side-link"><Icon name={app.icon} size={17} />{app.name}</a>
              ))}
            </div>
          )}
          {focused ? (
            <div className="card p-4!"><Details entry={focused} onPlay={() => setPlaying(focused)} /></div>
          ) : (
            <div className="card flex flex-col items-center gap-2 py-7 text-center text-[13px] text-muted">
              <IconSpot name="folder" />
              Select a file or folder to see its details.
            </div>
          )}
        </aside>
      </div>

      <AnimatePresence>
        {selected.length > 0 && isAdmin && (
          <motion.div
            initial={{ opacity: 0, y: 24, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 16, scale: 0.97 }}
            transition={{ duration: 0.3, ease: [0.2, 0.8, 0.2, 1] }}
            className="fixed bottom-6 left-1/2 z-40 flex -translate-x-1/2 flex-wrap items-center gap-1 rounded-full bg-ink py-1.5 pr-1.5 pl-5 text-white shadow-[var(--shadow-dock)]"
          >
            <span className="mr-2 text-[13px] font-semibold">
              {selected.length} selected
              <span className="font-medium text-[#A3A7AE]"> · {formatBytes(selectedEntries.reduce((s, e) => s + e.size, 0))}</span>
            </span>
            {selectedEntries.length === 1 && selectedEntries[0]!.kind === "file" && (
              <>
                <a href={fileUrl(selectedEntries[0]!.path)} className="dock-btn">
                  Download
                </a>
                <button
                  type="button"
                  className="dock-btn"
                  onClick={() => setLinksModal({ open: true, target: selectedEntries[0]!.path })}
                >
                  Share link
                </button>
              </>
            )}
            {selectedEntries.length === 1 && (
              <button
                type="button"
                className="dock-btn"
                onClick={() => {
                  const e = selectedEntries[0]!;
                  setNameDialog({ title: "Rename", label: "New name", initial: e.name, submit: (name) => api("/files/rename", { body: { path: e.path, name } }).then(() => (setSelected([]), load())) });
                }}
              >
                Rename
              </button>
            )}
            <button type="button" className="dock-btn" onClick={() => setPicker({ copy: false, paths: selected, done: () => (setSelected([]), load()) })}>
              Move
            </button>
            <button type="button" className="dock-btn" onClick={() => setPicker({ copy: true, paths: selected, done: load })}>
              Copy
            </button>
            {selectedEntries.length === 1 && isArchive(selectedEntries[0]!) && (
              <button type="button" className="dock-btn" onClick={() => void act(() => api("/files/extract", { body: { path: selectedEntries[0]!.path } }))}>
                Extract
              </button>
            )}
            {selectedEntries.length === 1 && (
              <button type="button" className="dock-btn" onClick={() => setPerms(selectedEntries[0]!)}>
                Permissions
              </button>
            )}
            <button
              type="button"
              className="dock-btn"
              onClick={() =>
                setNameDialog({
                  title: "Create ZIP archive",
                  label: "Archive name",
                  initial: "archive.zip",
                  submit: (archiveName) =>
                    api("/files/compress", { body: { folder: path, archiveName, paths: selected } }).then(() => {
                      setSelected([]);
                      load();
                    }),
                })
              }
            >
              Zip
            </button>
            <button
              type="button"
              className="dock-btn"
              onClick={() =>
                void act(() =>
                  api<{ trashed: number; ids?: number[] }>("/files/trash", { body: { paths: selected } }).then((res) => {
                    setSelected([]);
                    const ids = res.ids ?? [];
                    if (ids.length)
                      toast.action("ok", `Moved ${res.trashed} item${res.trashed === 1 ? "" : "s"} to Trash`, {
                        label: "Undo",
                        run: async () => {
                          for (const id of ids) await api(`/files/trash/${id}/restore`, { method: "POST" });
                          toast.ok("Restored");
                          void load();
                        },
                      });
                  }),
                )
              }
            >
              Trash
            </button>
            <button type="button" className="dock-btn bg-[#F2C4CE]! font-semibold text-rose!" onClick={removeSelected}>
              Delete
            </button>
          </motion.div>
        )}
      </AnimatePresence>

      <NameDialog request={nameDialog} onClose={() => setNameDialog(null)} />
      <FolderPicker request={picker} onClose={() => setPicker(null)} />
      <PermissionsDialog entry={perms} onClose={() => setPerms(null)} onSaved={load} />
      <VideoPlayer entry={playing} onClose={() => setPlaying(null)} />
      <Modal
        open={previewFile !== null}
        onClose={() => setPreviewFile(null)}
        width={780}
        title={previewFile?.entry.name ?? "Preview"}
        subtitle={previewFile ? `${previewFile.entry.path} · ${formatBytes(previewFile.entry.size)}` : undefined}
        footer={
          previewFile && (
            <>
              <a href={fileUrl(previewFile.entry.path)} className="btn btn-secondary">
                Download
              </a>
              <button type="button" className="btn" onClick={() => setPreviewFile(null)}>
                Close
              </button>
            </>
          )
        }
      >
        {previewFile &&
          (previewFile.text !== undefined ? (
            <pre className="max-h-[65vh] overflow-auto rounded-2xl bg-subtle p-4 font-mono text-xs leading-relaxed text-ink">
              {previewFile.text}
            </pre>
          ) : (
            <div className="flex justify-center rounded-2xl bg-subtle p-3">
              <img src={fileUrl(previewFile.entry.path, true)} alt={previewFile.entry.name} className="max-h-[65vh] rounded-xl object-contain" />
            </div>
          ))}
      </Modal>
      <RecycleBinModal open={trashOpen} onClose={() => setTrashOpen(false)} onRestored={load} />
      <ShareLinksModal open={linksModal.open} targetPath={linksModal.target} onClose={() => setLinksModal({ open: false, target: null })} />
      <SnapshotVersionsModal open={snapsOpen} path={path} onClose={() => setSnapsOpen(false)} />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

/**
 * Photos, Music and Movies for the Windows app. JSON goes through the Rust
 * side with this PC's device token (media API only); pictures, audio and
 * video load directly from the server with a 12-hour read-only media link.
 */
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { callBackend, type ClientConfig, type FolderSyncReport } from "./lib/bridge";
import type { LineIconName } from "./lib/lineIcons";
import { Icon, toast } from "./ui";

// ---------------------------------------------------------------------------
// Session and requests
// ---------------------------------------------------------------------------

interface Session { baseUrl: string; token: string; expiresAt: number }

let sessionCache: Promise<Session> | null = null;
export function mediaSession(): Promise<Session> {
  if (!sessionCache) {
    sessionCache = callBackend<Session>("media_session").then((s) => {
      // Refresh an hour before the link token runs out.
      const ms = Math.max(60_000, (s.expiresAt - 3600) * 1000 - Date.now());
      window.setTimeout(() => (sessionCache = null), ms);
      return s;
    });
    sessionCache.catch(() => (sessionCache = null));
  }
  return sessionCache;
}

export function mediaApi<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  return callBackend<T>("media_request", { method, path: `/api/v1/media${path}`, body: body ?? null });
}

/** Clipboard, handoff and device-status calls (same device key as media). */
export function featherApi<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  return callBackend<T>("media_request", { method, path: `/api/v1${path}`, body: body ?? null });
}

/** Sends the playing queue, at this second, to your other devices, and pauses here. */
export async function handOffMusic(): Promise<boolean> {
  const { queue, index, time } = useMusicStore.getState();
  if (!queue.length) return false;
  await featherApi("/handoff", "PUT", { kind: "music", payload: { tracks: queue.slice(0, 200), index: Math.min(index, 199), position: time } });
  audio?.pause();
  return true;
}

/** Starts a handed-off queue here at the right second. */
export function continueMusic(tracks: MTrack[], index: number, position: number) {
  playMusic(tracks, index);
  setTimeout(() => {
    if (audio) audio.currentTime = position;
  }, 900);
}

function useSession() {
  const [s, setS] = useState<Session | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => void mediaSession().then(setS, (e: unknown) => setError(String(e))), []);
  return { s, error };
}

const link = (s: Session, path: string) => `${s.baseUrl}/api/v1/media${path}${path.includes("?") ? "&" : "?"}mt=${encodeURIComponent(s.token)}`;

function useJson<T>(path: string | null, n = 0) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!path) return;
    let live = true;
    setError(null);
    mediaApi<T>(path).then((d) => live && setData(d), (e: unknown) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [path, n]);
  return { data, error, setData };
}

function Head({ title, sub, actions, tabs }: { title: string; sub?: ReactNode; actions?: ReactNode; tabs?: ReactNode }) {
  return (
    <div className="rise mb-6 flex flex-wrap items-end justify-between gap-4">
      <div className="min-w-0">
        <h1 className="text-[30px] leading-tight font-semibold tracking-[-0.03em]">{title}</h1>
        {sub && <p className="mt-1.5 text-[14.5px] text-muted">{sub}</p>}
      </div>
      <div className="flex flex-wrap items-center gap-2.5">{tabs}{actions}</div>
    </div>
  );
}

function Seg<T extends string>({ value, options, onChange }: { value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <div className="seg" role="tablist">
      {options.map(([v, l]) => <button key={v} type="button" role="tab" aria-selected={value === v} aria-pressed={value === v} onClick={() => onChange(v)}>{l}</button>)}
    </div>
  );
}

function Problem({ text }: { text: string }) {
  return <div className="card rounded-[16px] p-5 text-[14px] text-muted"><Icon name="alert" size={18} className="mb-2 text-warn" />{text}</div>;
}

function Empty({ icon, title, children }: { icon: LineIconName; title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-2 rounded-[16px] border border-dashed border-line px-6 py-14 text-center">
      <span className="flex size-12 items-center justify-center rounded-[14px] bg-panel text-white"><Icon name={icon} size={22} /></span>
      <p className="mt-2 text-[16px] font-semibold">{title}</p>
      <p className="max-w-md text-[13.5px] text-muted">{children}</p>
    </div>
  );
}

function fmtTime(secs: number | null | undefined) {
  if (!secs || !Number.isFinite(secs)) return "0:00";
  const s = Math.floor(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

// ---------------------------------------------------------------------------
// Photos
// ---------------------------------------------------------------------------

interface GItem { id: number; name: string; mediaType: "image" | "video"; thumb: number | null; takenAt: number | null; width: number | null; height: number | null; favorite: boolean; duration: number | null; place: string | null }
interface Bucket { year: number; month: number; count: number }
interface GAlbum { id: number; name: string; count: number; coverItemId: number | null; coverThumb: number | null; smart: boolean; ownerName: string; role: string }

const thumbPath = (id: number, v: number | null, size = "thumb") => `/gallery/items/${id}/thumb?size=${size}&v=${v ?? 0}`;

function PhotoGrid({ s, items, onOpen }: { s: Session; items: GItem[]; onOpen: (i: number) => void }) {
  return (
    <div className="grid gap-1.5" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(150px, 1fr))" }}>
      {items.map((it, i) => (
        <button key={it.id} type="button" onClick={() => onOpen(i)} className="relative aspect-square overflow-hidden rounded-[10px] bg-soft" aria-label={it.name}>
          {it.thumb ? <img src={link(s, thumbPath(it.id, it.thumb))} alt="" loading="lazy" className="size-full object-cover transition-transform duration-300 hover:scale-[1.04]" /> : <span className="flex size-full items-center justify-center text-muted"><Icon name="image" size={22} /></span>}
          {it.mediaType === "video" && <span className="absolute top-1.5 right-1.5 rounded-full bg-black/55 px-1.5 font-mono text-[10.5px] text-white">▶ {fmtTime(it.duration)}</span>}
          {it.favorite && <span className="absolute bottom-1.5 left-1.5 text-white drop-shadow"><Icon name="heart" size={14} /></span>}
        </button>
      ))}
    </div>
  );
}

function PhotoViewer({ s, items, index, onIndex, onClose }: { s: Session; items: GItem[]; index: number; onIndex: (i: number) => void; onClose: () => void }) {
  const it = items[index];
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      if (e.key === "ArrowRight" && index < items.length - 1) onIndex(index + 1);
      if (e.key === "ArrowLeft" && index > 0) onIndex(index - 1);
    };
    document.addEventListener("keydown", k);
    return () => document.removeEventListener("keydown", k);
  }, [index, items.length, onClose, onIndex]);
  if (!it) return null;
  return (
    <div className="fixed inset-0 z-50 flex flex-col bg-black text-white" role="dialog" aria-modal="true" aria-label={it.name}>
      <div className="flex items-center gap-2 p-3">
        <button type="button" className="flex size-9 items-center justify-center rounded-full hover:bg-white/15" onClick={onClose} aria-label="Close"><Icon name="arrowLeft" size={18} /></button>
        <div className="min-w-0 flex-1">
          <p className="truncate text-[14px] font-semibold">{it.takenAt ? new Date(it.takenAt * 1000).toLocaleString(undefined, { dateStyle: "long", timeStyle: "short", timeZone: "UTC" }) : it.name}</p>
          <p className="truncate text-[12px] text-white/60">{it.place ?? it.name} · {index + 1} of {items.length}</p>
        </div>
        <a className="flex size-9 items-center justify-center rounded-full hover:bg-white/15" href={link(s, `/gallery/items/${it.id}/file?download=true`)} aria-label="Download original"><Icon name="download" size={18} /></a>
      </div>
      <div className="relative flex min-h-0 flex-1 items-center justify-center p-4">
        {it.mediaType === "video"
          ? <video key={it.id} src={link(s, `/gallery/items/${it.id}/file`)} controls autoPlay className="max-h-full max-w-full" />
          : <img key={it.id} src={link(s, thumbPath(it.id, it.thumb, "preview"))} alt={it.name} className="max-h-full max-w-full object-contain" />}
        {index > 0 && <button type="button" onClick={() => onIndex(index - 1)} aria-label="Previous" className="absolute left-3 flex size-11 items-center justify-center rounded-full bg-black/40 hover:bg-black/70"><Icon name="chevronLeft" size={22} /></button>}
        {index < items.length - 1 && <button type="button" onClick={() => onIndex(index + 1)} aria-label="Next" className="absolute right-3 flex size-11 items-center justify-center rounded-full bg-black/40 hover:bg-black/70"><Icon name="chevronRight" size={22} /></button>}
      </div>
    </div>
  );
}

export function PhotosPage({ deviceId, deviceName }: { deviceId: string; deviceName: string }) {
  const { s, error: sessionError } = useSession();
  const [tab, setTab] = useState<"timeline" | "favorites" | "albums">("timeline");
  const [album, setAlbum] = useState<GAlbum | null>(null);
  const [months, setMonths] = useState(4);
  const buckets = useJson<Bucket[]>(tab === "timeline" ? "/gallery/timeline" : null);
  const [items, setItems] = useState<GItem[]>([]);
  const [open, setOpen] = useState<number | null>(null);
  const albums = useJson<GAlbum[]>(tab === "albums" ? "/gallery/albums" : null);

  useEffect(() => {
    let live = true;
    const run = async () => {
      if (album) return (await mediaApi<{ items: GItem[] }>(`/gallery/browse?album=${album.id}&limit=1000`)).items;
      if (tab === "favorites") return (await mediaApi<{ items: GItem[] }>(`/gallery/browse?view=favorites&limit=1000`)).items;
      if (tab !== "timeline" || !buckets.data) return [];
      const out: GItem[] = [];
      for (const b of buckets.data.slice(0, months)) {
        out.push(...(await mediaApi<{ items: GItem[] }>(`/gallery/browse?year=${b.year}&month=${b.month}&limit=1000`)).items);
      }
      return out;
    };
    run().then((x) => live && setItems(x), (e: unknown) => toast(false, String(e)));
    return () => {
      live = false;
    };
  }, [tab, album, buckets.data, months]);

  const backup = async () => {
    const picked = await callBackend<string | null>("pick_watch_folder");
    if (!picked) return;
    try {
      const target = picked.split(/[\/]/).filter(Boolean).pop() || "Pictures";
      const cfg = await callBackend<ClientConfig>("add_watch_folder", { localPath: picked, targetFolder: target });
      const folder = cfg.watchFolders.find((f) => f.localPath === picked);
      toast(true, "Backing up the folder. It appears in Photos when the first copy finishes.");
      if (folder) {
        const r = await callBackend<FolderSyncReport>("sync_folder_now", { id: folder.id });
        if (r.error) throw new Error(r.error);
      }
      // The server folder now exists, so Gallery can index it as a library.
      const path = `/Backups/${deviceId}/${folder?.targetFolder ?? target}`;
      const libs = await mediaApi<{ id: number; path: string }[]>("/gallery/libraries");
      let lib = libs.find((l) => l.path === path)?.id;
      if (!lib) lib = (await mediaApi<{ id: number }>("/gallery/libraries", "POST", { name: `${deviceName} · ${target}`, path })).id;
      await mediaApi(`/gallery/libraries/${lib}/scan`, "POST", {}).catch(() => {});
      toast(true, "Backed up. New photos show here as the server indexes them.");
    } catch (e) {
      toast(false, String(e));
    }
  };

  // Group the timeline by month for headings.
  const groups = useMemo(() => {
    const g: { key: string; label: string; start: number; items: GItem[] }[] = [];
    items.forEach((it, i) => {
      const d = it.takenAt ? new Date(it.takenAt * 1000) : null;
      const key = d ? `${d.getUTCFullYear()}-${d.getUTCMonth()}` : "none";
      let cur = g[g.length - 1];
      if (!cur || cur.key !== key) {
        cur = { key, label: d ? d.toLocaleString(undefined, { month: "long", year: "numeric", timeZone: "UTC" }) : "No date", start: i, items: [] };
        g.push(cur);
      }
      cur.items.push(it);
    });
    return g;
  }, [items]);

  if (sessionError) return <Problem text={`Photos need the server: ${sessionError}`} />;
  return (
    <>
      <Head title={album ? album.name : "Photos"} sub={album ? `${album.count} items` : buckets.data ? `${buckets.data.reduce((n, b) => n + b.count, 0).toLocaleString()} photos and videos on ${s ? new URL(s.baseUrl).hostname : "your server"}` : "From Feather Gallery"}
        tabs={!album && <Seg value={tab} onChange={(v) => { setTab(v); setAlbum(null); }} options={[["timeline", "Timeline"], ["favorites", "Favourites"], ["albums", "Albums"]]} />}
        actions={album ? <button type="button" className="btn btn-s" onClick={() => setAlbum(null)}><Icon name="arrowLeft" size={16} /> Albums</button> : <button type="button" className="btn btn-d" onClick={() => void backup()}><Icon name="upload" size={16} /> Back up a folder</button>} />
      {!s ? <div className="h-40 animate-pulse rounded-[16px] bg-soft" /> : tab === "albums" && !album ? (
        albums.data?.length === 0 ? <Empty icon="album" title="No albums yet">Make albums in Feather Gallery on the web; they show here.</Empty> : (
          <div className="grid gap-4" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(180px, 1fr))" }}>
            {albums.data?.map((a) => (
              <button key={a.id} type="button" onClick={() => setAlbum(a)} className="text-left">
                <span className="block aspect-square overflow-hidden rounded-[16px] bg-soft">{a.coverItemId && a.coverThumb ? <img src={link(s, thumbPath(a.coverItemId, a.coverThumb))} alt="" className="size-full object-cover" /> : null}</span>
                <span className="mt-2 block truncate text-[14px] font-semibold">{a.name}</span>
                <span className="text-[12.5px] text-muted">{a.count} items{a.role !== "owner" ? ` · ${a.ownerName}` : ""}</span>
              </button>
            ))}
          </div>
        )
      ) : items.length === 0 ? (
        <Empty icon="image" title="No photos yet">Back up a folder from this PC, or add a library in Feather Gallery on the web.</Empty>
      ) : (
        <>
          {groups.map((g) => (
            <section key={g.key} className="mb-6">
              <h2 className="mb-2.5 text-[17px] font-semibold tracking-[-0.01em]">{g.label} <span className="ml-1 font-mono text-[12px] font-normal text-muted">{g.items.length}</span></h2>
              <PhotoGrid s={s} items={g.items} onOpen={(i) => setOpen(g.start + i)} />
            </section>
          ))}
          {tab === "timeline" && !album && buckets.data && months < buckets.data.length && <button type="button" className="btn btn-s mx-auto flex" onClick={() => setMonths(months + 6)}>Show older months</button>}
        </>
      )}
      {open !== null && s && <PhotoViewer s={s} items={items} index={open} onIndex={setOpen} onClose={() => setOpen(null)} />}
      {buckets.error && <Problem text={buckets.error} />}
    </>
  );
}

// ---------------------------------------------------------------------------
// Music: one player for the whole window
// ---------------------------------------------------------------------------

export interface MTrack { id: number; name: string; title: string; artist: string; album: string; albumId: number | null; artistId: number | null; trackNo: number | null; duration: number | null; thumb: number | null; trackGain: number | null; albumGain: number | null }
interface MAlbum { id: number; name: string; artist: string; artistId: number; year: number | null; trackCount: number; coverId: number | null; coverThumb: number | null }
interface MArtist { id: number; name: string; albumCount: number; coverId: number | null; coverThumb: number | null }
interface MPlaylist { id: number; name: string; smart: boolean; trackCount: number }

const DIRECT = /\.(mp3|m4a|aac|flac|ogg|oga|opus|wav)$/i;

interface PlayerState { queue: MTrack[]; index: number; playing: boolean; time: number; duration: number }
let musicState: PlayerState = { queue: [], index: 0, playing: false, time: 0, duration: 0 };
const listeners = new Set<() => void>();
const useMusicStore = {
  getState: () => musicState,
  setState: (p: Partial<PlayerState>) => {
    musicState = { ...musicState, ...p };
    listeners.forEach((l) => l());
  },
};
function useMusic(): PlayerState;
function useMusic<T>(pick: (s: PlayerState) => T): T;
function useMusic<T>(pick?: (s: PlayerState) => T) {
  const sub = useCallback((l: () => void) => {
    listeners.add(l);
    return () => void listeners.delete(l);
  }, []);
  return useSyncExternalStore(sub, () => (pick ? pick(musicState) : musicState));
}
let audio: HTMLAudioElement | null = null;
let counted = false;

async function startTrack(i: number) {
  const { queue } = useMusicStore.getState();
  const t = queue[i];
  if (!t) return;
  const s = await mediaSession();
  if (!audio) {
    audio = new Audio();
    audio.addEventListener("timeupdate", () => {
      const a = audio!;
      useMusicStore.setState({ time: a.currentTime, duration: Number.isFinite(a.duration) ? a.duration : 0 });
      const cur = useMusicStore.getState().queue[useMusicStore.getState().index];
      if (cur && !counted && (a.currentTime >= 30 || (a.duration > 0 && a.currentTime >= a.duration / 2))) {
        counted = true;
        void mediaApi("/music/plays", "POST", { itemId: cur.id, seconds: a.currentTime }).catch(() => {});
      }
    });
    audio.addEventListener("play", () => useMusicStore.setState({ playing: true }));
    audio.addEventListener("pause", () => useMusicStore.setState({ playing: false }));
    audio.addEventListener("ended", () => musicSkip(1));
    if ("mediaSession" in navigator) {
      navigator.mediaSession.setActionHandler("play", () => void audio?.play());
      navigator.mediaSession.setActionHandler("pause", () => audio?.pause());
      navigator.mediaSession.setActionHandler("nexttrack", () => musicSkip(1));
      navigator.mediaSession.setActionHandler("previoustrack", () => musicSkip(-1));
    }
  }
  counted = false;
  audio.src = link(s, DIRECT.test(t.name) ? `/music/items/${t.id}/file` : `/music/items/${t.id}/stream`);
  // Album volume levelling (ReplayGain), never above full volume.
  const db = t.albumGain ?? t.trackGain ?? 0;
  audio.volume = Math.min(1, Math.max(0.05, 10 ** (db / 20)));
  useMusicStore.setState({ index: i, time: 0 });
  void audio.play().catch(() => {});
  if ("mediaSession" in navigator) {
    navigator.mediaSession.metadata = new MediaMetadata({ title: t.title, artist: t.artist, album: t.album, artwork: t.thumb ? [{ src: link(s, `/music/items/${t.id}/thumb?size=preview&v=${t.thumb}`), sizes: "1440x1440", type: "image/jpeg" }] : [] });
  }
}

export function playMusic(tracks: MTrack[], start = 0) {
  useMusicStore.setState({ queue: tracks });
  void startTrack(start);
}

export function musicSkip(d: 1 | -1) {
  const { index, queue } = useMusicStore.getState();
  const n = index + d;
  if (n >= 0 && n < queue.length) void startTrack(n);
  else if (d === 1) useMusicStore.setState({ playing: false });
}

export function MusicBar() {
  const { queue, index, playing, time, duration } = useMusic();
  const [s, setS] = useState<Session | null>(null);
  useEffect(() => void mediaSession().then(setS, () => {}), [queue.length]);
  const t = queue[index];
  if (!t) return null;
  return (
    <div className="card fixed right-6 bottom-6 z-40 flex w-[460px] items-center gap-3 rounded-[18px] p-2.5 shadow-xl">
      <span className="size-12 flex-none overflow-hidden rounded-[12px] bg-soft">{s && t.thumb && <img src={link(s, `/music/items/${t.id}/thumb?v=${t.thumb}`)} alt="" className="size-full object-cover" />}</span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-[13.5px] font-semibold">{t.title}</p>
        <p className="truncate text-[12px] text-muted">{t.artist}</p>
        <div className="mt-1.5 flex items-center gap-2 font-mono text-[10.5px] text-muted">
          <span>{fmtTime(time)}</span>
          <button type="button" aria-label="Seek" className="group relative h-3 flex-1" onClick={(e) => { const r = e.currentTarget.getBoundingClientRect(); if (audio && duration) audio.currentTime = ((e.clientX - r.left) / r.width) * duration; }}>
            <span className="absolute inset-x-0 top-1/2 h-1 -translate-y-1/2 rounded-full bg-line" />
            <span className="absolute top-1/2 left-0 h-1 -translate-y-1/2 rounded-full bg-[currentColor] text-ink" style={{ width: `${duration ? (time / duration) * 100 : 0}%` }} />
          </button>
          <span>{fmtTime(duration)}</span>
        </div>
      </div>
      <button type="button" className="flex size-8 items-center justify-center rounded-full hover:bg-soft" onClick={() => musicSkip(-1)} aria-label="Previous"><Icon name="chevronLeft" size={18} /></button>
      <button type="button" className="flex size-10 items-center justify-center rounded-full bg-panel text-white" onClick={() => (audio?.paused ? void audio.play() : audio?.pause())} aria-label={playing ? "Pause" : "Play"}><Icon name={playing ? "pause" : "play"} size={18} /></button>
      <button type="button" className="flex size-8 items-center justify-center rounded-full hover:bg-soft" onClick={() => musicSkip(1)} aria-label="Next"><Icon name="chevronRight" size={18} /></button>
      <button type="button" className="flex size-8 items-center justify-center rounded-full opacity-60 hover:bg-soft hover:opacity-100" onClick={() => void handOffMusic()} aria-label="Continue on another device" title="Continue on another device"><Icon name="send" size={16} /></button>
    </div>
  );
}

function TrackRows({ s, tracks }: { s: Session; tracks: MTrack[] }) {
  const current = useMusic((x) => x.queue[x.index]?.id);
  return (
    <ol className="divide-y divide-line">
      {tracks.map((t, i) => (
        <li key={`${t.id}-${i}`}>
          <button type="button" onClick={() => playMusic(tracks, i)} className={`flex w-full items-center gap-3 rounded-[12px] px-2 py-2 text-left hover:bg-soft ${current === t.id ? "bg-soft" : ""}`}>
            <span className="size-10 flex-none overflow-hidden rounded-[10px] bg-soft">{t.thumb && <img src={link(s, `/music/items/${t.id}/thumb?v=${t.thumb}`)} alt="" loading="lazy" className="size-full object-cover" />}</span>
            <span className="min-w-0 flex-1"><span className="block truncate text-[14px] font-semibold">{t.title}</span><span className="block truncate text-[12.5px] text-muted">{t.artist} · {t.album}</span></span>
            <span className="font-mono text-[12px] text-muted">{fmtTime(t.duration)}</span>
          </button>
        </li>
      ))}
    </ol>
  );
}

export function MusicPage() {
  const { s, error } = useSession();
  const [tab, setTab] = useState<"albums" | "artists" | "songs" | "playlists">("albums");
  const [detail, setDetail] = useState<{ title: string; sub: string; path: string; key: "tracks" | "list" } | null>(null);
  const [q, setQ] = useState("");
  const albums = useJson<MAlbum[]>(tab === "albums" && !detail ? `/music/albums?sort=recent&limit=500${q ? `&q=${encodeURIComponent(q)}` : ""}` : null);
  const artists = useJson<MArtist[]>(tab === "artists" && !detail ? `/music/artists${q ? `?q=${encodeURIComponent(q)}` : ""}` : null);
  const songs = useJson<MTrack[]>(tab === "songs" && !detail ? `/music/tracks?sort=title&limit=500${q ? `&q=${encodeURIComponent(q)}` : ""}` : null);
  const playlists = useJson<MPlaylist[]>(tab === "playlists" && !detail ? "/music/playlists" : null);
  const det = useJson<{ tracks?: MTrack[]; topTracks?: MTrack[] } | MTrack[]>(detail?.path ?? null);
  const detTracks: MTrack[] = Array.isArray(det.data) ? det.data : det.data?.tracks ?? [];
  if (error) return <Problem text={`Music needs the server: ${error}`} />;
  const cover = (id: number | null, v: number | null) => (s && id && v ? link(s, `/music/items/${id}/thumb?v=${v}`) : null);
  return (
    <>
      <Head title={detail ? detail.title : "Music"} sub={detail?.sub ?? "From Feather Music. Windows media keys and the volume flyout control playback."}
        tabs={!detail && <Seg value={tab} onChange={setTab} options={[["albums", "Albums"], ["artists", "Artists"], ["songs", "Songs"], ["playlists", "Playlists"]]} />}
        actions={detail ? <>
          <button type="button" className="btn btn-d" disabled={!detTracks.length} onClick={() => playMusic(detTracks)}><Icon name="play" size={16} /> Play</button>
          <button type="button" className="btn btn-s" onClick={() => setDetail(null)}><Icon name="arrowLeft" size={16} /> Back</button>
        </> : <input className="input w-56" placeholder="Search" value={q} onChange={(e) => setQ(e.target.value)} aria-label="Search music" />} />
      {!s ? <div className="h-40 animate-pulse rounded-[16px] bg-soft" /> : detail ? <TrackRows s={s} tracks={detTracks} /> : (
        <>
          {tab === "albums" && (albums.data?.length === 0 ? <Empty icon="app-music" title="No music yet">Add a music library in Feather Music on the web.</Empty> : (
            <div className="grid gap-4" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(160px, 1fr))" }}>
              {albums.data?.map((a) => (
                <button key={a.id} type="button" className="text-left" onClick={() => setDetail({ title: a.name, sub: `${a.artist}${a.year ? ` · ${a.year}` : ""}`, path: `/music/albums/${a.id}`, key: "tracks" })}>
                  <span className="block aspect-square overflow-hidden rounded-[14px] bg-soft">{cover(a.coverId, a.coverThumb) && <img src={cover(a.coverId, a.coverThumb)!} alt="" loading="lazy" className="size-full object-cover" />}</span>
                  <span className="mt-2 block truncate text-[14px] font-semibold">{a.name}</span>
                  <span className="block truncate text-[12.5px] text-muted">{a.artist}</span>
                </button>
              ))}
            </div>
          ))}
          {tab === "artists" && (
            <div className="grid gap-4" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(140px, 1fr))" }}>
              {artists.data?.map((a) => (
                <button key={a.id} type="button" className="text-center" onClick={() => setDetail({ title: a.name, sub: `${a.albumCount} albums`, path: `/music/tracks?artist=${a.id}&limit=2000`, key: "list" })}>
                  <span className="mx-auto block aspect-square w-full overflow-hidden rounded-full bg-soft">{cover(a.coverId, a.coverThumb) && <img src={cover(a.coverId, a.coverThumb)!} alt="" loading="lazy" className="size-full object-cover" />}</span>
                  <span className="mt-2 block truncate text-[13.5px] font-semibold">{a.name}</span>
                </button>
              ))}
            </div>
          )}
          {tab === "songs" && songs.data && <TrackRows s={s} tracks={songs.data} />}
          {tab === "playlists" && (
            <div className="grid gap-3" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(240px, 1fr))" }}>
              {playlists.data?.map((p) => (
                <button key={p.id} type="button" className="card flex items-center gap-3 rounded-[16px] p-3 text-left hover:bg-soft" onClick={() => setDetail({ title: p.name, sub: p.smart ? "Smart playlist" : `${p.trackCount} songs`, path: `/music/playlists/${p.id}`, key: "tracks" })}>
                  <span className="flex size-11 items-center justify-center rounded-[12px] bg-panel text-white"><Icon name={p.smart ? "sparkles" : "list"} size={18} /></span>
                  <span className="min-w-0"><span className="block truncate text-[14px] font-semibold">{p.name}</span><span className="text-[12.5px] text-muted">{p.smart ? "Smart" : `${p.trackCount} songs`}</span></span>
                </button>
              ))}
            </div>
          )}
        </>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// Movies
// ---------------------------------------------------------------------------

interface VCard { id: number; kind: "movie" | "episode"; showId: number | null; title: string; year: number | null; duration: number | null; thumb: number | null; hasBackdrop: boolean; position: number; completed: boolean; showTitle: string | null; season: number | null; episode: number | null; plot: string | null }
interface VShow { id: number; title: string; year: number | null; hasPoster: boolean; episodes: number; watched: number }
interface VDetails { item: VCard; playback: "direct" | "remux" | "transcode"; next: VCard | null; intro: { start: number; end: number } | null }

function VideoPlayer({ s, id, onClose, onNext, room: joined }: { s: Session; id: number; onClose: () => void; onNext: (id: number) => void; room?: string | null }) {
  const video = useRef<HTMLVideoElement>(null);
  // Watch together: the same rooms as the web dashboard and the phone app.
  const [room, setRoom] = useState<string | null>(joined ?? null);
  const [note, setNote] = useState<string | null>(null);
  const sock = useRef<WebSocket | null>(null);
  const remote = useRef(false);
  const [d, setD] = useState<VDetails | null>(null);
  const [base, setBase] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  const session = useRef<string | null>(null);
  const [t, setT] = useState(0);
  useEffect(() => void mediaApi<VDetails>(`/movies/details/${id}`).then(setD, (e: unknown) => setErr(String(e))), [id]);
  const pos = useCallback(() => base + (video.current?.currentTime ?? 0), [base]);
  const save = useCallback(() => void mediaApi(`/movies/details/${id}/progress`, "PUT", { position: pos() }).catch(() => {}), [id, pos]);
  useEffect(() => {
    const el = video.current;
    if (!d || !el) return;
    const start = !d.item.completed && d.item.position > 30 ? d.item.position : 0;
    let h: { destroy: () => void } | null = null;
    if (d.playback === "direct") {
      el.src = link(s, `/movies/items/${id}/file`);
      el.currentTime = start;
    } else if (d.playback === "remux") {
      setBase(start);
      el.src = link(s, `/movies/items/${id}/stream?start=${start.toFixed(1)}`);
    } else {
      void mediaApi<{ session: string; playlist: string }>(`/movies/details/${id}/hls`, "POST", {}).then(async (r) => {
        session.current = r.session;
        const { default: Hls } = await import("hls.js");
        const url = `${s.baseUrl}${r.playlist}`;
        const add = (u: string) => `${u}${u.includes("?") ? "&" : "?"}mt=${encodeURIComponent(s.token)}`;
        if (Hls.isSupported()) {
          const hls = new Hls({ startPosition: start, xhrSetup: (xhr, u) => xhr.open("GET", add(u), true) });
          h = hls;
          hls.loadSource(url);
          hls.attachMedia(el);
        } else el.src = add(url);
      }, (e: unknown) => setErr(String(e)));
    }
    void el.play().catch(() => {});
    const timer = window.setInterval(save, 10000);
    return () => {
      window.clearInterval(timer);
      h?.destroy();
      if (session.current) void mediaApi(`/movies/hls/${session.current}/stop`, "DELETE").catch(() => {});
    };
  }, [d, id, s, save]);
  const close = () => {
    save();
    onClose();
  };
  useEffect(() => {
    if (!room) return;
    const ws = new WebSocket(link(s, `/movies/together/${room}`).replace(/^http/, "ws"));
    sock.current = ws;
    ws.onmessage = (ev) => {
      const m = JSON.parse(String(ev.data)) as { type: string; from: string; position?: number };
      const el = video.current;
      if (m.type === "joined" || m.type === "left") {
        setNote(`${m.from} ${m.type === "joined" ? "joined" : "left"}`);
        if (m.type === "joined" && el) ws.send(JSON.stringify({ type: el.paused ? "pause" : "play", position: pos() }));
        return;
      }
      if (!el) return;
      remote.current = true;
      if (typeof m.position === "number" && Math.abs(pos() - m.position) > 1.5) el.currentTime = Math.max(0, m.position - base);
      if (m.type === "play") void el.play().catch(() => {});
      if (m.type === "pause") el.pause();
      window.setTimeout(() => (remote.current = false), 400);
    };
    ws.onerror = () => setNote("Watch together lost its connection.");
    return () => ws.close();
  }, [room, s, pos, base]);
  const share = (type: "play" | "pause" | "seek") => {
    if (remote.current || sock.current?.readyState !== WebSocket.OPEN) return;
    sock.current.send(JSON.stringify({ type, position: pos() }));
  };
  const startRoom = async () => {
    try {
      const r = await mediaApi<{ room: string }>("/movies/together", "POST", { itemId: id });
      setRoom(r.room);
      setNote(`Share this code: ${r.room}`);
    } catch (e) {
      setNote(String(e));
    }
  };
  const inIntro = d?.intro && t >= d.intro.start && t < d.intro.end - 1;
  return (
    <div className="fixed inset-0 z-50 bg-black" role="dialog" aria-modal="true">
      <video ref={video} controls className="size-full" onTimeUpdate={() => setT(pos())} onPlay={() => share("play")} onPause={() => { save(); share("pause"); }} onSeeked={() => share("seek")} onEnded={() => { save(); if (d?.next) onNext(d.next.id); }} />
      <div className="absolute top-3 right-3 flex flex-col items-end gap-1.5">
        <button type="button" onClick={() => void (room ? undefined : startRoom())} className="rounded-full bg-black/55 px-4 py-2 text-[13px] font-semibold text-white hover:bg-black/80">
          {room ? `Together · ${room}` : "Watch together"}
        </button>
        {note && <span className="rounded-full bg-black/55 px-3 py-1 text-[12px] text-white">{note}</span>}
      </div>
      <button type="button" onClick={close} className="absolute top-3 left-3 flex size-10 items-center justify-center rounded-full bg-black/50 text-white hover:bg-black/80" aria-label="Close"><Icon name="arrowLeft" size={18} /></button>
      {inIntro && <button type="button" onClick={() => { if (video.current && d?.intro) video.current.currentTime = d.intro.end - base; }} className="absolute right-6 bottom-20 rounded-full bg-white px-5 py-2 text-[14px] font-semibold text-black">Skip intro</button>}
      {err && <p className="absolute top-1/2 left-1/2 -translate-1/2 rounded-[14px] bg-black/80 p-4 text-white">{err}</p>}
    </div>
  );
}

export function MoviesPage() {
  const { s, error } = useSession();
  const [tab, setTab] = useState<"home" | "movies" | "shows">("home");
  const [playing, setPlaying] = useState<number | null>(null);
  const [joinRoom, setJoinRoom] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [joinErr, setJoinErr] = useState<string | null>(null);
  const [show, setShow] = useState<VShow | null>(null);
  const join = async () => {
    try {
      const r = await mediaApi<{ itemId: number }>(`/movies/together/${code.trim().toUpperCase()}/item`);
      setJoinErr(null);
      setJoinRoom(code.trim().toUpperCase());
      setPlaying(r.itemId);
    } catch {
      setJoinErr("No one is watching with that code.");
    }
  };
  const home = useJson<{ continueWatching: VCard[]; nextUp: VCard[]; recentMovies: VCard[] }>(tab === "home" ? "/movies/home" : null, playing ?? 0);
  const movies = useJson<VCard[]>(tab === "movies" ? "/movies/browse?sort=title" : null);
  const shows = useJson<VShow[]>(tab === "shows" && !show ? "/movies/shows" : null);
  const showData = useJson<{ seasons: { season: number; episodes: VCard[] }[] }>(show ? `/movies/shows/${show.id}` : null, playing ?? 0);
  if (error) return <Problem text={`Movies need the server: ${error}`} />;
  const posterOf = (c: VCard) => (s && c.thumb ? link(s, `/movies/items/${c.id}/thumb?v=${c.thumb}`) : null);
  const Poster = ({ c }: { c: VCard }) => {
    const wide = c.kind === "episode";
    const art = posterOf(c) ?? (wide && s && c.showId ? link(s, `/movies/shows/${c.showId}/art/backdrop`) : null);
    return (
    <button type="button" className="text-left" onClick={() => setPlaying(c.id)}>
      <span className={`relative block overflow-hidden rounded-[14px] bg-soft ${wide ? "aspect-video" : "aspect-[2/3]"}`}>
        {art ? <img src={art} alt="" loading="lazy" className="size-full object-cover" onError={(e) => (e.currentTarget.style.visibility = "hidden")} /> : <span className="flex size-full items-center justify-center p-3 text-center text-[13px] font-semibold text-muted">{c.title}</span>}
        {wide && <span className="absolute top-2 left-2 rounded-full bg-black/60 px-2 py-0.5 font-mono text-[11px] text-white">S{c.season} · E{c.episode}</span>}
        {c.position > 0 && c.duration && !c.completed && <span className="absolute inset-x-2 bottom-2 h-1 rounded-full bg-white/40"><span className="block h-full rounded-full bg-white" style={{ width: `${(c.position / c.duration) * 100}%` }} /></span>}
      </span>
      <span className="mt-2 block truncate text-[13.5px] font-semibold">{c.title}</span>
      <span className="block truncate text-[12px] text-muted">{wide ? c.showTitle : c.year ?? ""}</span>
    </button>
    );
  };
  const grid = (list: VCard[]) => <div className="grid gap-4" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(${list.every((c) => c.kind === "episode") ? 240 : 150}px, 1fr))` }}>{list.map((c) => <Poster key={c.id} c={c} />)}</div>;
  return (
    <>
      <Head title={show ? show.title : "Movies"} sub={show ? `${show.episodes} episodes` : "From Feather Movies. Resumes where you stopped on any device."}
        tabs={!show && <Seg value={tab} onChange={setTab} options={[["home", "Home"], ["movies", "Movies"], ["shows", "Shows"]]} />}
        actions={show ? <button type="button" className="btn btn-s" onClick={() => setShow(null)}><Icon name="arrowLeft" size={16} /> Shows</button> : (
          <span className="flex items-center gap-2">
            <input value={code} onChange={(e) => setCode(e.target.value.toUpperCase().slice(0, 6))} placeholder="Join code" aria-label="Watch together code" className="w-28 rounded-full border border-line bg-panel/5 px-3 py-1.5 font-mono text-[13px]" />
            <button type="button" className="btn btn-s" disabled={code.length !== 6} onClick={() => void join()}>Join</button>
          </span>
        )} />
      {joinErr && <p className="mb-3 text-[13px] text-muted">{joinErr}</p>}
      {!s ? <div className="h-40 animate-pulse rounded-[16px] bg-soft" /> : show ? (
        showData.data?.seasons.map((x) => <section key={x.season} className="mb-6"><h2 className="mb-2.5 text-[17px] font-semibold">{x.season === 0 ? "Specials" : `Season ${x.season}`}</h2>{grid(x.episodes)}</section>)
      ) : tab === "home" ? (
        <>
          {home.data && !home.data.continueWatching.length && !home.data.nextUp.length && !home.data.recentMovies.length && <Empty icon="app-movies" title="No movies yet">Add a video library in Feather Movies on the web.</Empty>}
          {!!home.data?.continueWatching.length && <section className="mb-7"><h2 className="mb-2.5 text-[17px] font-semibold">Continue watching</h2>{grid(home.data.continueWatching)}</section>}
          {!!home.data?.nextUp.length && <section className="mb-7"><h2 className="mb-2.5 text-[17px] font-semibold">Next up</h2>{grid(home.data.nextUp)}</section>}
          {!!home.data?.recentMovies.length && <section className="mb-7"><h2 className="mb-2.5 text-[17px] font-semibold">Recently added</h2>{grid(home.data.recentMovies)}</section>}
        </>
      ) : tab === "movies" ? (movies.data ? grid(movies.data) : null) : (
        <div className="grid gap-4" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(150px, 1fr))" }}>
          {shows.data?.map((x) => (
            <button key={x.id} type="button" className="text-left" onClick={() => setShow(x)}>
              <span className="block aspect-[2/3] overflow-hidden rounded-[14px] bg-soft">{x.hasPoster && <img src={link(s, `/movies/shows/${x.id}/art/poster`)} alt="" loading="lazy" className="size-full object-cover" />}</span>
              <span className="mt-2 block truncate text-[13.5px] font-semibold">{x.title}</span>
              <span className="text-[12px] text-muted">{x.episodes - x.watched} unwatched</span>
            </button>
          ))}
        </div>
      )}
      {playing !== null && s && <VideoPlayer s={s} id={playing} room={joinRoom} onClose={() => { setPlaying(null); setJoinRoom(null); }} onNext={(n) => setPlaying(n)} />}
    </>
  );
}

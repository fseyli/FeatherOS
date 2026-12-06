import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { HelpButton } from "../components/HelpGuide";
import { Icon, type IconName } from "../components/icons";
import { ConfirmDialog, EmptyState, Notice, type ConfirmRequest } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { nativeApps } from "../lib/nativeApps";
import { useRouteRest } from "../lib/router";
import { useAuth } from "../store/auth";
import { LibraryManagement } from "./media/MediaControls";
import { useLibrary } from "./media/media";
import { cover, longTime, M, time, type Album, type Artist, type Genre, type Playlist, type Rules, type Station, type Track } from "./music/api";
import { Cover, ImportDialog, MusicSettings, PlayButtons, PlaylistEditor, TrackList } from "./music/Parts";
import { playStation, playTracks, usePlayer } from "./music/player";

type Section = "home" | "artists" | "artist" | "albums" | "album" | "songs" | "favorites" | "genres" | "genre" | "playlists" | "playlist" | "radio" | "stats";

const NAV: { id: Section; label: string; icon: IconName }[] = [
  { id: "home", label: "Home", icon: "home" },
  { id: "artists", label: "Artists", icon: "user" },
  { id: "albums", label: "Albums", icon: "album" },
  { id: "songs", label: "Songs", icon: "app-music" },
  { id: "favorites", label: "Favourites", icon: "heart" },
  { id: "genres", label: "Genres", icon: "tag" },
  { id: "playlists", label: "Playlists", icon: "list" },
  { id: "radio", label: "Radio", icon: "radio" },
  { id: "stats", label: "Listening", icon: "activity" },
];

function useData<T>(path: string | null, deps: unknown[] = []) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    if (!path) return;
    let live = true;
    setError(null);
    api<T>(path).then((d) => live && setData(d), (e: unknown) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, n, ...deps]);
  return { data, error, reload: () => setN((x) => x + 1), setData };
}

function Shelf({ title, children, action }: { title: string; children: ReactNode; action?: ReactNode }) {
  return (
    <section className="mb-9">
      <div className="mb-3 flex items-end justify-between gap-3"><h2 className="font-display text-xl font-bold tracking-tight text-ink">{title}</h2>{action}</div>
      {children}
    </section>
  );
}

function AlbumGrid({ albums, row = false }: { albums: Album[]; row?: boolean }) {
  return (
    <div className={row ? "-mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2 [scrollbar-width:none]" : "grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-4 2xl:grid-cols-6"}>
      {albums.map((a) => (
        <a key={a.id} href={`#/music/album/${a.id}`} className={`group block ${row ? "w-40 flex-none snap-start sm:w-44" : ""}`}>
          <div className="relative">
            <Cover src={cover(a.coverId, a.coverThumb)} className="aspect-square w-full" />
            <button type="button" aria-label={`Play ${a.name}`} onClick={(e) => { e.preventDefault(); void api<{ tracks: Track[] }>(`${M}/albums/${a.id}`).then((r) => playTracks(r.tracks)); }}
              className="absolute right-2 bottom-2 grid size-11 translate-y-1 place-items-center rounded-full bg-ink text-white opacity-0 shadow-lg transition group-hover:translate-y-0 group-hover:opacity-100 focus:opacity-100"><Icon name="play" size={18} /></button>
          </div>
          <p className="mt-2 truncate text-[14px] font-semibold text-ink">{a.name}</p>
          <p className="truncate text-xs text-muted">{a.artist}{a.year ? ` · ${a.year}` : ""}</p>
        </a>
      ))}
    </div>
  );
}

function ArtistGrid({ artists }: { artists: Artist[] }) {
  return (
    <div className="grid grid-cols-3 gap-5 sm:grid-cols-4 lg:grid-cols-6 2xl:grid-cols-8">
      {artists.map((a) => (
        <a key={a.id} href={`#/music/artist/${a.id}`} className="group block text-center">
          <Cover src={cover(a.coverId, a.coverThumb)} round icon="user" className="aspect-square w-full" />
          <p className="mt-2 truncate text-[13.5px] font-semibold text-ink">{a.name}</p>
          <p className="text-xs text-muted">{a.albumCount} album{a.albumCount === 1 ? "" : "s"}</p>
        </a>
      ))}
    </div>
  );
}

function Loading() {
  return <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">{[0, 1, 2, 3].map((i) => <div key={i} className="skeleton aspect-square rounded-[18px]" />)}</div>;
}

interface Home {
  recentAlbums: Album[];
  mostPlayed: Track[];
  forgotten: Track[];
  onThisDay: Track[];
  recentlyPlayed: Track[];
  genres: Genre[];
  counts: { tracks: number; albums: number; artists: number };
}

function HomeView({ onSetup }: { onSetup: () => void }) {
  const { data, error } = useData<Home>(`${M}/home`);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <Loading />;
  if (!data.counts.tracks) {
    return <EmptyState icon="app-music" illustration="noMedia" title="No music yet" action={<button type="button" className="btn btn-primary" onClick={onSetup}>Add a music folder</button>}>Choose a folder from Feather Files. Artists, albums and covers are read from the files' tags.</EmptyState>;
  }
  return (
    <>
      <div className="mb-8 grid grid-cols-3 gap-3">
        {([["Songs", data.counts.tracks], ["Albums", data.counts.albums], ["Artists", data.counts.artists]] as const).map(([l, n]) => (
          <div key={l} className="rounded-[22px] bg-panel p-4 text-white"><p className="text-xs text-white/60">{l}</p><p className="font-display text-2xl font-extrabold tabular-nums">{n.toLocaleString()}</p></div>
        ))}
      </div>
      {data.recentAlbums.length > 0 && <Shelf title="Recently added" action={<a href="#/music/albums" className="text-sm font-semibold text-muted hover:text-ink">All albums</a>}><AlbumGrid albums={data.recentAlbums} row /></Shelf>}
      {data.recentlyPlayed.length > 0 && <Shelf title="Recently played" action={<PlayButtons tracks={data.recentlyPlayed} />}><TrackList tracks={data.recentlyPlayed.slice(0, 6)} /></Shelf>}
      <div className="grid gap-8 xl:grid-cols-2">
        {data.mostPlayed.length > 0 && <Shelf title="Your most played"><TrackList tracks={data.mostPlayed.slice(0, 6)} /></Shelf>}
        {data.forgotten.length > 0 && <Shelf title="Forgotten favourites" action={<button type="button" className="btn btn-secondary" onClick={() => playTracks(data.forgotten)}><Icon name="play" size={15} /> Play</button>}><TrackList tracks={data.forgotten.slice(0, 6)} /></Shelf>}
        {data.onThisDay.length > 0 && <Shelf title="On this day you played"><TrackList tracks={data.onThisDay.slice(0, 6)} /></Shelf>}
      </div>
      {data.genres.length > 0 && (
        <Shelf title="Genres">
          <div className="flex flex-wrap gap-2">{data.genres.map((g) => <a key={g.name} href={`#/music/genre/${encodeURIComponent(g.name)}`} className="chip bg-surface px-3.5 py-2 text-[13px] ring-1 ring-line hover:bg-[var(--surface-2)]">{g.name} <span className="font-mono text-xs text-muted">{g.trackCount}</span></a>)}</div>
        </Shelf>
      )}
    </>
  );
}

function ArtistView({ id }: { id: number }) {
  const { data, error } = useData<{ artist: { id: number; name: string }; albums: Album[]; topTracks: Track[]; related: { id: number; name: string }[] }>(`${M}/artists/${id}`);
  const all = useData<Track[]>(`${M}/tracks?artist=${id}&limit=2000`);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <Loading />;
  const first = data.albums.find((a) => a.coverId);
  return (
    <>
      <header className="mb-8 flex flex-col gap-5 rounded-[28px] bg-panel p-6 text-white sm:flex-row sm:items-center">
        <Cover src={first ? cover(first.coverId, first.coverThumb) : null} round icon="user" className="size-28 flex-none sm:size-36" />
        <div className="min-w-0 flex-1">
          <p className="text-xs font-semibold tracking-wide text-white/55 uppercase">Artist</p>
          <h2 className="truncate font-display text-3xl font-extrabold tracking-tight sm:text-4xl">{data.artist.name}</h2>
          <p className="mt-1 text-sm text-white/60">{data.albums.length} album{data.albums.length === 1 ? "" : "s"} · {(all.data ?? []).length} songs</p>
          <div className="mt-4 [&_.btn-secondary]:bg-white/10 [&_.btn-secondary]:text-white [&_.btn-primary]:bg-white [&_.btn-primary]:text-black"><PlayButtons tracks={all.data ?? []} radioArtist={id} /></div>
        </div>
      </header>
      {data.topTracks.some((t) => t.plays > 0) && <Shelf title="Popular with you"><TrackList tracks={data.topTracks} /></Shelf>}
      <Shelf title="Albums"><AlbumGrid albums={data.albums} /></Shelf>
      {data.related.length > 0 && (
        <Shelf title="Similar in your library">
          <div className="flex flex-wrap gap-2">{data.related.map((r) => <a key={r.id} href={`#/music/artist/${r.id}`} className="chip bg-surface px-3.5 py-2 text-[13px] ring-1 ring-line hover:bg-[var(--surface-2)]"><Icon name="user" size={13} /> {r.name}</a>)}</div>
        </Shelf>
      )}
    </>
  );
}

function AlbumView({ id }: { id: number }) {
  const { data, error, setData } = useData<{ album: Album; tracks: Track[] }>(`${M}/albums/${id}`);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <Loading />;
  const a = data.album;
  const discs = new Set(data.tracks.map((t) => t.discNo ?? 1)).size;
  const best = data.tracks.find((t) => t.bitDepth || t.sampleRate);
  return (
    <>
      <header className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Cover src={cover(a.coverId, a.coverThumb, "preview")} className="aspect-square w-full max-w-64 flex-none shadow-xl" />
        <div className="min-w-0">
          <p className="text-xs font-semibold tracking-wide text-muted uppercase">Album</p>
          <h2 className="font-display text-3xl font-extrabold tracking-tight text-ink sm:text-4xl">{a.name}</h2>
          <p className="mt-1 text-sm text-muted"><a href={`#/music/artist/${a.artistId}`} className="font-semibold text-ink hover:underline">{a.artist}</a>{a.year ? ` · ${a.year}` : ""}{a.genre ? ` · ${a.genre}` : ""} · {a.trackCount} songs · {longTime(a.duration)}</p>
          {best && <p className="mt-1 font-mono text-[11px] text-muted">{[best.sampleRate && `${(best.sampleRate / 1000).toFixed(1)} kHz`, best.bitDepth && `${best.bitDepth}-bit`, best.bitrate && `${best.bitrate} kbps`].filter(Boolean).join(" · ")}</p>}
          <div className="mt-4"><PlayButtons tracks={data.tracks} /></div>
        </div>
      </header>
      {discs > 1 ? [...new Set(data.tracks.map((t) => t.discNo ?? 1))].map((d) => (
        <section key={d} className="mb-5"><h3 className="mb-1 px-2 text-xs font-semibold text-muted">Disc {d}</h3>
          <TrackList tracks={data.tracks.filter((t) => (t.discNo ?? 1) === d)} showAlbum={false} showCover={false} numbered onChanged={(t) => setData({ ...data, tracks: data.tracks.map((x) => (x.id === t.id ? t : x)) })} />
        </section>
      )) : <TrackList tracks={data.tracks} showAlbum={false} showCover={false} numbered onChanged={(t) => setData({ ...data, tracks: data.tracks.map((x) => (x.id === t.id ? t : x)) })} />}
    </>
  );
}

function SongsView({ favorites, q }: { favorites: boolean; q: string }) {
  const [sort, setSort] = useState("album");
  const [limit, setLimit] = useState(300);
  const { data, error, setData } = useData<Track[]>(`${M}/tracks?sort=${sort}&limit=${limit}${favorites ? "&favorite=true" : ""}${q ? `&q=${encodeURIComponent(q)}` : ""}`);
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center gap-3">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">{favorites ? "Favourites" : "Songs"}</h2>
        <span className="flex-1" />
        <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="Order" className="rounded-xl border border-line bg-surface px-3 py-2 text-[13px]">
          <option value="album">By album</option><option value="title">By title</option><option value="added">Recently added</option><option value="played">Most played</option><option value="year">By year</option>
        </select>
        {data && <PlayButtons tracks={data} />}
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {!data ? <div className="skeleton h-64 rounded-[22px]" /> : data.length === 0 ? <EmptyState icon={favorites ? "heart" : "app-music"} title={favorites ? "No favourites yet" : "No songs"}>{favorites ? "Tap the heart next to a song." : "Add a music folder under Libraries."}</EmptyState> : (
        <>
          <TrackList tracks={data} onChanged={(t) => setData(data.map((x) => (x.id === t.id ? t : x)))} />
          {data.length >= limit && <button type="button" className="btn btn-secondary mx-auto mt-4 flex" onClick={() => setLimit(limit + 500)}>Show more</button>}
        </>
      )}
    </>
  );
}

function AlbumsView() {
  const [sort, setSort] = useState("recent");
  const { data, error } = useData<Album[]>(`${M}/albums?sort=${sort}&limit=1000`);
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center gap-3">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">Albums</h2>
        <span className="flex-1" />
        <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="Order" className="rounded-xl border border-line bg-surface px-3 py-2 text-[13px]">
          <option value="recent">Recently added</option><option value="name">By name</option><option value="artist">By artist</option><option value="year">By year</option><option value="played">Most played</option><option value="random">Shuffled</option>
        </select>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {!data ? <Loading /> : <AlbumGrid albums={data} />}
    </>
  );
}

function GenreView({ name }: { name: string }) {
  const albums = useData<Album[]>(`${M}/albums?genre=${encodeURIComponent(name)}&limit=500`);
  const tracks = useData<Track[]>(`${M}/tracks?genre=${encodeURIComponent(name)}&limit=2000`);
  return (
    <>
      <div className="mb-5 flex flex-wrap items-center gap-3"><h2 className="font-display text-3xl font-extrabold tracking-tight text-ink">{name}</h2><span className="flex-1" /><PlayButtons tracks={tracks.data ?? []} /></div>
      {albums.data ? <Shelf title="Albums"><AlbumGrid albums={albums.data} /></Shelf> : <Loading />}
    </>
  );
}

function PlaylistsView({ onNew, onImport }: { onNew: (smart: boolean) => void; onImport: () => void }) {
  const { data, error } = useData<Playlist[]>(`${M}/playlists`);
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">Playlists</h2>
        <span className="flex-1" />
        <button type="button" className="btn btn-secondary" onClick={onImport}><Icon name="upload" size={15} /> Import</button>
        <button type="button" className="btn btn-secondary" onClick={() => onNew(true)}><Icon name="sparkles" size={15} /> Smart</button>
        <button type="button" className="btn btn-primary" onClick={() => onNew(false)}><Icon name="plus" size={15} /> New</button>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {data?.length === 0 && <EmptyState icon="list" title="No playlists yet">Make one, or a smart playlist that picks songs by genre, era, rating or how often you play them.</EmptyState>}
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {data?.map((p) => (
          <a key={p.id} href={`#/music/playlist/${p.id}`} className="card flex items-center gap-4 p-4! hover:bg-[var(--surface-2)]">
            <span className="grid size-14 flex-none place-items-center rounded-2xl bg-ink text-white"><Icon name={p.smart ? "sparkles" : "list"} size={22} /></span>
            <span className="min-w-0"><span className="block truncate text-[15px] font-semibold text-ink">{p.name}</span><span className="text-xs text-muted">{p.smart ? "Smart" : `${p.trackCount} songs`}{p.shared ? " · shared" : ""}{p.ownerName ? ` · ${p.ownerName}` : ""}</span></span>
          </a>
        ))}
      </div>
    </>
  );
}

function PlaylistView({ id, onEdit }: { id: number; onEdit: (p: Playlist & { rules?: Rules | null }) => void }) {
  const me = useAuth((s) => s.user?.username);
  const { data, error, reload, setData } = useData<{ playlist: Playlist; rules: Rules | null; tracks: Track[] }>(`${M}/playlists/${id}`);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <Loading />;
  const p = data.playlist;
  const mine = p.ownerName === me;
  const reorder = async (from: number, to: number) => {
    if (to < 0 || to >= data.tracks.length) return;
    const list = [...data.tracks];
    const [t] = list.splice(from, 1);
    list.splice(to, 0, t!);
    setData({ ...data, tracks: list });
    await api(`${M}/playlists/${id}`, { method: "PUT", body: { itemIds: list.map((x) => x.id) } }).catch(reload);
  };
  const remove = async (i: number) => {
    const list = data.tracks.filter((_, j) => j !== i);
    setData({ ...data, tracks: list });
    await api(`${M}/playlists/${id}`, { method: "PUT", body: { itemIds: list.map((x) => x.id) } }).catch(reload);
  };
  const total = data.tracks.reduce((s, t) => s + (t.duration ?? 0), 0);
  return (
    <>
      <header className="mb-6 flex flex-col gap-4 rounded-[28px] bg-panel p-6 text-white sm:flex-row sm:items-center">
        <span className="grid size-24 flex-none place-items-center rounded-[22px] bg-white/10"><Icon name={p.smart ? "sparkles" : "list"} size={36} /></span>
        <div className="min-w-0 flex-1">
          <p className="text-xs font-semibold tracking-wide text-white/55 uppercase">{p.smart ? "Smart playlist" : "Playlist"}</p>
          <h2 className="truncate font-display text-3xl font-extrabold tracking-tight">{p.name}</h2>
          {p.description && <p className="text-sm text-white/65">{p.description}</p>}
          <p className="mt-1 text-xs text-white/55">{data.tracks.length} songs · {longTime(total)} · {mine ? "yours" : p.ownerName}{p.shared ? " · shared" : ""}</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn bg-white text-black" disabled={!data.tracks.length} onClick={() => playTracks(data.tracks)}><Icon name="play" size={16} /> Play</button>
          <button type="button" className="btn btn-on-dark" disabled={!data.tracks.length} onClick={() => playTracks(data.tracks, 0, true)}><Icon name="shuffle" size={16} /></button>
          <a className="btn btn-on-dark" href={`/api${M}/playlists/${id}/m3u`} aria-label="Export M3U"><Icon name="download" size={16} /></a>
          {mine && <button type="button" className="btn btn-on-dark" onClick={() => onEdit({ ...p, rules: data.rules })} aria-label="Edit"><Icon name="edit" size={16} /></button>}
          {mine && <button type="button" className="btn btn-on-dark" aria-label="Delete playlist" onClick={() => setConfirm({ title: `Delete “${p.name}”?`, body: "The playlist is removed. Songs stay in your library.", confirmLabel: "Delete", danger: true, run: async () => { await api(`${M}/playlists/${id}`, { method: "DELETE" }); location.hash = "#/music/playlists"; } })}><Icon name="trash" size={16} /></button>}
        </div>
      </header>
      {p.smart && <p className="mb-3 text-xs text-muted">Matching songs are picked again each time you open this playlist.</p>}
      <TrackList tracks={data.tracks} onChanged={(t) => setData({ ...data, tracks: data.tracks.map((x) => (x.id === t.id ? t : x)) })}
        extra={mine && !p.smart ? (_, i) => (
          <span className="hidden gap-0.5 sm:flex">
            <button type="button" aria-label="Move up" onClick={() => void reorder(i, i - 1)} className="grid size-7 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="chevronUp" size={14} /></button>
            <button type="button" aria-label="Move down" onClick={() => void reorder(i, i + 1)} className="grid size-7 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="chevronDown" size={14} /></button>
            <button type="button" aria-label="Remove from playlist" onClick={() => void remove(i)} className="grid size-7 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="close" size={14} /></button>
          </span>
        ) : undefined} />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

function RadioView() {
  const { data, error, reload } = useData<Station[]>(`${M}/stations`);
  const station = usePlayer((s) => s.station);
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [msg, setMsg] = useState<string | null>(null);
  const add = async (e: FormEvent) => {
    e.preventDefault();
    try {
      await api(`${M}/stations`, { method: "POST", body: { name, streamUrl: url } });
      setName("");
      setUrl("");
      reload();
    } catch (err) {
      setMsg(errorMessage(err));
    }
  };
  return (
    <>
      <h2 className="mb-1 font-display text-2xl font-bold tracking-tight text-ink">Internet radio</h2>
      <p className="mb-4 text-sm text-muted">Add the stream address of any station you are allowed to listen to. Your browser plays it directly.</p>
      {(error || msg) && <Notice tone="error">{error ?? msg}</Notice>}
      <form onSubmit={add} className="card mb-5 grid gap-3 sm:grid-cols-[1fr_2fr_auto]">
        <label className="field">Name<input value={name} onChange={(e) => setName(e.target.value)} required maxLength={100} /></label>
        <label className="field">Stream address<input value={url} onChange={(e) => setUrl(e.target.value)} required placeholder="https://…/stream.mp3" /></label>
        <button type="submit" className="btn btn-primary self-end"><Icon name="plus" size={15} /> Add</button>
      </form>
      <ul className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {data?.map((s) => (
          <li key={s.id} className="card flex items-center gap-3 p-4!">
            <button type="button" onClick={() => playStation(s)} aria-label={`Play ${s.name}`} className={`grid size-12 flex-none place-items-center rounded-2xl ${station?.id === s.id ? "bg-ink text-white" : "bg-[var(--surface-2)] text-ink"}`}><Icon name={station?.id === s.id ? "wifi" : "play"} size={18} /></button>
            <span className="min-w-0 flex-1"><span className="block truncate text-[14px] font-semibold text-ink">{s.name}</span><span className="block truncate font-mono text-[11px] text-muted">{s.streamUrl}</span></span>
            <button type="button" aria-label={`Remove ${s.name}`} onClick={() => void api(`${M}/stations/${s.id}`, { method: "DELETE" }).then(reload)} className="grid size-8 place-items-center rounded-full text-muted hover:bg-[var(--surface-2)]"><Icon name="trash" size={15} /></button>
          </li>
        ))}
      </ul>
    </>
  );
}

interface Stats {
  days: number;
  plays: number;
  seconds: number;
  topArtists: { id: number; name: string; plays: number }[];
  topAlbums: { id: number; name: string; plays: number }[];
  topTracks: { id: number; name: string; plays: number }[];
  byDay: { day: string; plays: number; seconds: number }[];
}

function StatsView() {
  const [days, setDays] = useState(30);
  const { data, error } = useData<Stats>(`${M}/stats?days=${days}`);
  // Every day of the period, including days without listening.
  const series = (() => {
    if (!data) return [];
    const byDay = new Map(data.byDay.map((d) => [d.day, d]));
    const out: { day: string; seconds: number }[] = [];
    for (let i = data.days - 1; i >= 0; i--) {
      const day = new Date(Date.now() - i * 86400000).toISOString().slice(0, 10);
      out.push({ day, seconds: byDay.get(day)?.seconds ?? 0 });
    }
    return out;
  })();
  const max = Math.max(1, ...series.map((d) => d.seconds));
  const top = (title: string, rows: { id: number; name: string; plays: number }[], link: (id: number) => string | null) => (
    <section className="card">
      <h3 className="mb-2 text-[15px] font-bold text-ink">{title}</h3>
      {rows.length === 0 ? <p className="text-sm text-muted">Nothing yet.</p> : (
        <ol className="space-y-1.5">{rows.map((r, i) => {
          const href = link(r.id);
          return (
            <li key={r.id} className="flex items-center gap-3 text-[13.5px]">
              <span className="w-5 font-mono text-xs text-muted">{i + 1}</span>
              {href ? <a href={href} className="min-w-0 flex-1 truncate font-semibold text-ink hover:underline">{r.name}</a> : <span className="min-w-0 flex-1 truncate font-semibold text-ink">{r.name}</span>}
              <span className="font-mono text-xs text-muted">{r.plays}</span>
            </li>
          );
        })}</ol>
      )}
    </section>
  );
  return (
    <>
      <div className="mb-5 flex flex-wrap items-center gap-3">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">Your listening</h2>
        <span className="flex-1" />
        <div className="seg" role="tablist">{[7, 30, 365].map((d) => <button key={d} type="button" role="tab" aria-selected={days === d} onClick={() => setDays(d)}>{d === 7 ? "Week" : d === 30 ? "Month" : "Year"}</button>)}</div>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {data && (
        <>
          <div className="mb-5 grid gap-3 sm:grid-cols-3">
            <div className="rounded-[22px] bg-panel p-5 text-white"><p className="text-xs text-white/60">Plays</p><p className="font-display text-3xl font-extrabold tabular-nums">{data.plays.toLocaleString()}</p></div>
            <div className="rounded-[22px] bg-panel p-5 text-white"><p className="text-xs text-white/60">Listening time</p><p className="font-display text-3xl font-extrabold">{longTime(data.seconds)}</p></div>
            <div className="rounded-[22px] bg-panel p-5 text-white"><p className="text-xs text-white/60">Top artist</p><p className="truncate font-display text-2xl font-extrabold">{data.topArtists[0]?.name ?? "—"}</p></div>
          </div>
          <section className="card mb-5">
            <h3 className="mb-3 text-[15px] font-bold text-ink">Listening per day</h3>
            <div className="flex h-32 items-end gap-[2px]" role="img" aria-label={`Listening time per day over the last ${data.days} days`}>
              {series.map((d) => <span key={d.day} title={`${d.day}: ${time(d.seconds)}`} className={`max-w-7 min-w-px flex-1 rounded-t ${d.seconds ? "bg-ink" : "bg-[var(--surface-3)]"}`} style={{ height: d.seconds ? `${Math.max(6, (d.seconds / max) * 100)}%` : "3px" }} />)}
            </div>
            <div className="mt-1.5 flex justify-between font-mono text-[10.5px] text-muted"><span>{series[0]?.day}</span><span>today</span></div>
          </section>
          <div className="grid gap-5 lg:grid-cols-3">
            {top("Artists", data.topArtists, (id) => `#/music/artist/${id}`)}
            {top("Albums", data.topAlbums, (id) => `#/music/album/${id}`)}
            {top("Songs", data.topTracks, () => null)}
          </div>
        </>
      )}
    </>
  );
}

function SearchView({ q }: { q: string }) {
  const { data, error } = useData<{ artists: Artist[]; albums: Album[]; tracks: Track[] }>(`${M}/search?q=${encodeURIComponent(q)}`);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <Loading />;
  if (!data.artists.length && !data.albums.length && !data.tracks.length) return <EmptyState icon="search" title="Nothing found">Try an artist, album, song title or genre.</EmptyState>;
  return (
    <>
      {data.artists.length > 0 && <Shelf title="Artists"><ArtistGrid artists={data.artists} /></Shelf>}
      {data.albums.length > 0 && <Shelf title="Albums"><AlbumGrid albums={data.albums} row /></Shelf>}
      {data.tracks.length > 0 && <Shelf title="Songs"><TrackList tracks={data.tracks} /></Shelf>}
    </>
  );
}

export function Music() {
  const rest = useRouteRest();
  const [first = "", second] = rest.split("/").filter(Boolean);
  const section = (NAV.some((n) => n.id === first) || ["artist", "album", "genre", "playlist"].includes(first) ? first : "home") as Section;
  const library = useLibrary("music");
  const [search, setSearch] = useState("");
  const [q, setQ] = useState("");
  const [dialog, setDialog] = useState<null | "settings" | "import" | "new" | "newSmart">(null);
  const [editing, setEditing] = useState<(Playlist & { rules?: Rules | null }) | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    const t = window.setTimeout(() => setQ(search.trim()), 300);
    return () => window.clearTimeout(t);
  }, [search]);
  useEffect(() => setSearch(""), [first, second]);
  const genres = useData<Genre[]>(section === "genres" ? `${M}/genres` : null);
  const artists = useData<Artist[]>(section === "artists" ? `${M}/artists` : null);

  let body: ReactNode;
  if (q) body = <SearchView q={q} />;
  else if (section === "artist" && second) body = <ArtistView id={Number(second)} />;
  else if (section === "album" && second) body = <AlbumView id={Number(second)} />;
  else if (section === "genre" && second) body = <GenreView name={second} />;
  else if (section === "playlist" && second) body = <PlaylistView key={`${second}-${n}`} id={Number(second)} onEdit={setEditing} />;
  else if (section === "artists") body = <><h2 className="mb-4 font-display text-2xl font-bold tracking-tight text-ink">Artists</h2>{artists.data ? <ArtistGrid artists={artists.data} /> : <Loading />}</>;
  else if (section === "albums") body = <AlbumsView />;
  else if (section === "songs" || section === "favorites") body = <SongsView favorites={section === "favorites"} q="" />;
  else if (section === "genres") body = (
    <>
      <h2 className="mb-4 font-display text-2xl font-bold tracking-tight text-ink">Genres</h2>
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">{genres.data?.map((g) => (
        <a key={g.name} href={`#/music/genre/${encodeURIComponent(g.name)}`} className="rounded-[22px] bg-panel p-5 text-white hover:opacity-90">
          <p className="truncate font-display text-xl font-bold">{g.name}</p><p className="text-xs text-white/60">{g.albumCount} albums · {g.trackCount} songs</p>
        </a>
      ))}</div>
    </>
  );
  else if (section === "playlists") body = <PlaylistsView key={n} onNew={(smart) => setDialog(smart ? "newSmart" : "new")} onImport={() => setDialog("import")} />;
  else if (section === "radio") body = <RadioView />;
  else if (section === "stats") body = <StatsView />;
  else body = <HomeView onSetup={() => [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Libraries")?.click()} />;

  return (
    <div className="native-app-page mt-8 space-y-5 pb-36">
      <header className="flex flex-wrap items-center gap-3">
        <span className={`flex size-12 shrink-0 items-center justify-center rounded-2xl ${nativeApps.music.tone}`}><Icon name={nativeApps.music.icon} size={25} /></span>
        <span className="flex items-center gap-2.5"><h1 className="font-display text-3xl font-extrabold tracking-tight sm:text-4xl">Music</h1><HelpButton topic="music" /></span>
        <form role="search" className="order-last w-full sm:order-none sm:ml-4 sm:w-auto sm:max-w-md sm:flex-1" onSubmit={(e) => e.preventDefault()}>
          <label className="flex items-center gap-2 rounded-full bg-surface px-4 py-2.5 ring-1 ring-line focus-within:ring-ink">
            <Icon name="search" size={17} className="text-muted" />
            <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Artists, albums, songs…" aria-label="Search music" className="min-w-0 flex-1 bg-transparent text-[14px] outline-none" />
            {search && <button type="button" aria-label="Clear search" onClick={() => setSearch("")} className="text-muted"><Icon name="close" size={15} /></button>}
          </label>
        </form>
        <span className="flex-1" />
        <div className="flex items-center gap-2">
          <LibraryManagement model={library} />
          <button type="button" className="btn btn-secondary" onClick={() => setDialog("settings")} aria-label="Music settings"><Icon name="sliders" size={16} /></button>
        </div>
      </header>
      <div className="grid items-start gap-5 lg:grid-cols-[220px_minmax(0,1fr)]">
        <nav aria-label="Music" className="card flex gap-1 overflow-x-auto p-2! [scrollbar-width:none] lg:sticky lg:top-6 lg:flex-col lg:overflow-visible">
          {NAV.map((item) => {
            const active = section === item.id || (item.id === "artists" && section === "artist") || (item.id === "albums" && section === "album") || (item.id === "genres" && section === "genre") || (item.id === "playlists" && section === "playlist");
            return <a key={item.id} href={`#/music${item.id === "home" ? "" : `/${item.id}`}`} aria-current={active ? "page" : undefined} className={`side-link flex-none ${active ? "active" : ""}`}><Icon name={item.icon} size={17} /> {item.label}</a>;
          })}
        </nav>
        <main className="min-w-0">{body}</main>
      </div>
      <MusicSettings open={dialog === "settings"} onClose={() => setDialog(null)} />
      <ImportDialog open={dialog === "import"} onClose={() => setDialog(null)} onDone={(id) => { location.hash = `#/music/playlist/${id}`; }} />
      <PlaylistEditor open={dialog === "new" || dialog === "newSmart" || editing !== null} smart={dialog === "newSmart"} playlist={editing}
        onClose={() => { setDialog(null); setEditing(null); }} onSaved={(id) => { setN((x) => x + 1); location.hash = `#/music/playlist/${id}`; }} />
    </div>
  );
}

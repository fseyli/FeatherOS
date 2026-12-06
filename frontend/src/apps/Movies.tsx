import { useEffect, useState, type ReactNode } from "react";
import { HelpButton } from "../components/HelpGuide";
import { Icon, type IconName } from "../components/icons";
import { EmptyState, Modal, Notice } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { nativeApps } from "../lib/nativeApps";
import { useRouteRest } from "../lib/router";
import { useAuth } from "../store/auth";
import { LibraryManagement } from "./media/MediaControls";
import { useLibrary } from "./media/media";
import { backdrop, episodeLabel, genresOf, poster, runtime, showArt, V, type Card, type Details, type ShowCard } from "./movies/api";
import { Player } from "./movies/Player";

type Section = "home" | "movies" | "shows" | "show" | "movie" | "watchlist" | "collections" | "together";

const NAV: { id: Section; label: string; icon: IconName }[] = [
  { id: "home", label: "Home", icon: "home" },
  { id: "movies", label: "Movies", icon: "app-movies" },
  { id: "shows", label: "Shows", icon: "tv" },
  { id: "watchlist", label: "Watchlist", icon: "bookmark" },
  { id: "collections", label: "Collections", icon: "layers" },
];

function useData<T>(path: string | null, n = 0) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!path) return;
    let live = true;
    setError(null);
    api<T>(path).then((d) => live && setData(d), (e: unknown) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [path, n]);
  return { data, error, setData };
}

function Progress({ c }: { c: Card }) {
  if (c.completed) return <span className="absolute top-2 right-2 grid size-6 place-items-center rounded-full bg-ink text-white"><Icon name="check" size={13} /></span>;
  if (!c.position || !c.duration) return null;
  return <span className="absolute inset-x-2 bottom-2 h-1 overflow-hidden rounded-full bg-white/35"><span className="block h-full bg-white" style={{ width: `${Math.min(100, (c.position / c.duration) * 100)}%` }} /></span>;
}

function PosterCard({ c, onOpen }: { c: Card; onOpen: (c: Card) => void }) {
  const src = poster(c);
  return (
    <button type="button" onClick={() => onOpen(c)} className="group w-full text-left">
      <span className="relative block aspect-[2/3] overflow-hidden rounded-[18px] bg-[var(--surface-3)] shadow-sm">
        {src ? <img src={src} alt="" loading="lazy" className="size-full object-cover transition-transform duration-500 group-hover:scale-[1.04]" /> : <span className="grid size-full place-items-center p-3 text-center text-sm font-semibold text-muted">{c.title}</span>}
        <Progress c={c} />
      </span>
      <span className="mt-2 block truncate text-[13.5px] font-semibold text-ink">{c.kind === "episode" ? c.showTitle : c.title}</span>
      <span className="block truncate text-xs text-muted">{c.kind === "episode" ? `${episodeLabel(c)} · ${c.title}` : [c.year, runtime(c.duration)].filter(Boolean).join(" · ")}</span>
    </button>
  );
}

function WideCard({ c, onPlay }: { c: Card; onPlay: (c: Card) => void }) {
  const src = poster(c, "preview");
  return (
    <button type="button" onClick={() => onPlay(c)} className="group w-72 flex-none snap-start text-left">
      <span className="relative block aspect-video overflow-hidden rounded-[18px] bg-[var(--surface-3)]">
        {c.hasBackdrop ? <img src={backdrop(c.id)} alt="" loading="lazy" className="size-full object-cover" />
          : src ? <img src={src} alt="" loading="lazy" className="size-full object-cover" />
            : c.showId ? <img src={showArt(c.showId, "backdrop")} alt="" loading="lazy" className="size-full object-cover" onError={(e) => { e.currentTarget.style.display = "none"; }} /> : null}
        <span className="absolute inset-0 grid place-items-center bg-black/0 transition group-hover:bg-black/30"><span className="grid size-12 scale-90 place-items-center rounded-full bg-white text-black opacity-0 transition group-hover:scale-100 group-hover:opacity-100"><Icon name="play" size={20} /></span></span>
        <Progress c={c} />
      </span>
      <span className="mt-2 block truncate text-[13.5px] font-semibold text-ink">{c.kind === "episode" ? `${c.showTitle} · ${episodeLabel(c)}` : c.title}</span>
      <span className="block truncate text-xs text-muted">{c.kind === "episode" ? c.title : runtime(c.duration)}{c.position > 0 && c.duration ? ` · ${runtime(c.duration - c.position)} left` : ""}</span>
    </button>
  );
}

function Row({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mb-9">
      <h2 className="mb-3 font-display text-xl font-bold tracking-tight text-ink">{title}</h2>
      <div className="-mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2 [scrollbar-width:none]">{children}</div>
    </section>
  );
}

function Grid({ children }: { children: ReactNode }) {
  return <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-6 2xl:grid-cols-7">{children}</div>;
}

interface Home {
  hero: Card[];
  continueWatching: Card[];
  nextUp: Card[];
  recentMovies: Card[];
  recentEpisodes: Card[];
  watchlist: Card[];
  counts: { movies: number; shows: number };
}

function Hero({ items, onPlay, onOpen }: { items: Card[]; onPlay: (c: Card) => void; onOpen: (c: Card) => void }) {
  const [i, setI] = useState(0);
  useEffect(() => {
    if (items.length < 2) return;
    const t = window.setInterval(() => setI((x) => (x + 1) % items.length), 9000);
    return () => window.clearInterval(t);
  }, [items.length]);
  const c = items[i];
  if (!c) return null;
  return (
    <section className="relative mb-9 overflow-hidden rounded-[28px] bg-panel text-white" aria-roledescription="carousel">
      <div className="relative aspect-[16/7] min-h-[300px] w-full">
        {c.hasBackdrop ? <img key={c.id} src={backdrop(c.id)} alt="" className="absolute inset-0 size-full animate-[fade-in_600ms_ease-out] object-cover" /> : poster(c, "preview") && <img src={poster(c, "preview")!} alt="" className="absolute inset-0 size-full scale-110 object-cover blur-2xl" />}
        <span className="absolute inset-0 bg-gradient-to-r from-black/85 via-black/45 to-transparent" />
        <div className="absolute bottom-0 left-0 max-w-xl p-6 sm:p-10">
          <p className="text-xs font-semibold tracking-wide text-white/60 uppercase">Recently added</p>
          <h2 className="mt-1 font-display text-3xl font-extrabold tracking-tight sm:text-5xl">{c.title}</h2>
          <p className="mt-2 text-sm text-white/70">{[c.year, runtime(c.duration), c.contentRating, genresOf(c).slice(0, 3).join(", ")].filter(Boolean).join(" · ")}</p>
          {c.plot && <p className="mt-3 line-clamp-3 text-[14.5px] text-white/85">{c.plot}</p>}
          <div className="mt-5 flex gap-2">
            <button type="button" className="btn bg-white text-black hover:bg-white/90" onClick={() => onPlay(c)}><Icon name="play" size={16} /> {c.position > 30 ? "Resume" : "Play"}</button>
            <button type="button" className="btn btn-on-dark" onClick={() => onOpen(c)}><Icon name="info" size={16} /> Details</button>
          </div>
        </div>
        {items.length > 1 && <div className="absolute right-6 bottom-6 flex gap-1.5">{items.map((x, j) => <button key={x.id} type="button" aria-label={`Show ${x.title}`} onClick={() => setI(j)} className={`h-1.5 rounded-full transition-all ${j === i ? "w-6 bg-white" : "w-1.5 bg-white/45"}`} />)}</div>}
      </div>
    </section>
  );
}

function HomeView({ onPlay, onOpen, onSetup }: { onPlay: (c: Card) => void; onOpen: (c: Card) => void; onSetup: () => void }) {
  const { data, error } = useData<Home>(`${V}/home`);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <div className="skeleton aspect-[16/7] rounded-[28px]" />;
  if (!data.counts.movies && !data.counts.shows) {
    return <EmptyState icon="app-movies" illustration="noMedia" title="No movies or shows yet" action={<button type="button" className="btn btn-primary" onClick={onSetup}>Add a video folder</button>}>Point a library at your movies and TV folders. Titles, seasons and artwork come from file names, folders and .nfo files, with nothing sent online.</EmptyState>;
  }
  return (
    <>
      <Hero items={data.hero} onPlay={onPlay} onOpen={onOpen} />
      {data.continueWatching.length > 0 && <Row title="Continue watching">{data.continueWatching.map((c) => <WideCard key={c.id} c={c} onPlay={onPlay} />)}</Row>}
      {data.nextUp.length > 0 && <Row title="Next up">{data.nextUp.map((c) => <WideCard key={c.id} c={c} onPlay={onPlay} />)}</Row>}
      {data.recentMovies.length > 0 && <Row title="Recently added movies">{data.recentMovies.map((c) => <div key={c.id} className="w-36 flex-none snap-start sm:w-40"><PosterCard c={c} onOpen={onOpen} /></div>)}</Row>}
      {data.recentEpisodes.length > 0 && <Row title="New episodes">{data.recentEpisodes.map((c) => <WideCard key={c.id} c={c} onPlay={onPlay} />)}</Row>}
      {data.watchlist.length > 0 && <Row title="Your watchlist">{data.watchlist.map((c) => <div key={c.id} className="w-36 flex-none snap-start sm:w-40"><PosterCard c={c} onOpen={onOpen} /></div>)}</Row>}
    </>
  );
}

function MoviesView({ onOpen, watchlist = false, q }: { onOpen: (c: Card) => void; watchlist?: boolean; q: string }) {
  const [sort, setSort] = useState("title");
  const [genre, setGenre] = useState("");
  const [unwatched, setUnwatched] = useState(false);
  const genres = useData<{ name: string; count: number }[]>(`${V}/genres`);
  const path = `${V}/browse?kind=${watchlist ? "all" : "movie"}&sort=${sort}${genre ? `&genre=${encodeURIComponent(genre)}` : ""}${unwatched ? "&unwatched=true" : ""}${watchlist ? "&watchlist=true" : ""}${q ? `&q=${encodeURIComponent(q)}` : ""}`;
  const { data, error } = useData<Card[]>(path);
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">{q ? `Results for “${q}”` : watchlist ? "Watchlist" : "Movies"}</h2>
        {data && <span className="font-mono text-xs text-muted">{data.length}</span>}
        <span className="flex-1" />
        {!watchlist && (
          <>
            <select value={genre} onChange={(e) => setGenre(e.target.value)} aria-label="Genre" className="rounded-xl border border-line bg-surface px-3 py-2 text-[13px]"><option value="">All genres</option>{genres.data?.map((g) => <option key={g.name} value={g.name}>{g.name} ({g.count})</option>)}</select>
            <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="Order" className="rounded-xl border border-line bg-surface px-3 py-2 text-[13px]"><option value="title">A–Z</option><option value="added">Recently added</option><option value="year">Newest</option><option value="duration">Longest</option></select>
            <label className="flex items-center gap-2 text-[13px]"><input type="checkbox" className="size-4 accent-teal" checked={unwatched} onChange={(e) => setUnwatched(e.target.checked)} /> Unwatched</label>
          </>
        )}
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {!data ? <div className="grid grid-cols-3 gap-4 sm:grid-cols-6">{[0, 1, 2, 3, 4, 5].map((i) => <div key={i} className="skeleton aspect-[2/3] rounded-[18px]" />)}</div>
        : data.length === 0 ? <EmptyState icon={watchlist ? "bookmark" : "app-movies"} title={watchlist ? "Your watchlist is empty" : "Nothing here"}>{watchlist ? "Add movies and episodes with the bookmark on their page." : "Try another filter."}</EmptyState>
          : <Grid>{data.map((c) => <PosterCard key={c.id} c={c} onOpen={onOpen} />)}</Grid>}
    </>
  );
}

function ShowsView() {
  const { data, error } = useData<ShowCard[]>(`${V}/shows`);
  return (
    <>
      <h2 className="mb-4 font-display text-2xl font-bold tracking-tight text-ink">Shows</h2>
      {error && <Notice tone="error">{error}</Notice>}
      {data?.length === 0 && <EmptyState icon="tv" title="No shows yet">Episodes are found by names like S01E02 or 1x02, in folders such as Show/Season 1.</EmptyState>}
      <Grid>
        {data?.map((s) => (
          <a key={s.id} href={`#/movies/show/${s.id}`} className="group block">
            <span className="relative block aspect-[2/3] overflow-hidden rounded-[18px] bg-[var(--surface-3)]">
              {s.hasPoster ? <img src={showArt(s.id, "poster")} alt="" loading="lazy" className="size-full object-cover transition-transform duration-500 group-hover:scale-[1.04]" /> : s.coverItem && s.coverThumb ? <img src={poster({ id: s.coverItem, thumb: s.coverThumb })!} alt="" className="size-full object-cover" /> : <span className="grid size-full place-items-center p-3 text-center text-sm font-semibold text-muted">{s.title}</span>}
              {s.watched > 0 && s.watched < s.episodes && <span className="absolute top-2 right-2 rounded-full bg-ink px-2 py-0.5 font-mono text-[11px] text-white">{s.episodes - s.watched}</span>}
              {s.watched === s.episodes && <span className="absolute top-2 right-2 grid size-6 place-items-center rounded-full bg-ink text-white"><Icon name="check" size={13} /></span>}
            </span>
            <span className="mt-2 block truncate text-[13.5px] font-semibold text-ink">{s.title}</span>
            <span className="block text-xs text-muted">{[s.year, `${s.seasons} season${s.seasons === 1 ? "" : "s"}`, `${s.episodes} episodes`].filter(Boolean).join(" · ")}</span>
          </a>
        ))}
      </Grid>
    </>
  );
}

function ShowView({ id, onPlay }: { id: number; onPlay: (c: Card) => void }) {
  const [n, setN] = useState(0);
  const { data, error } = useData<{ show: ShowCard; plot: string | null; contentRating: string | null; seasons: { season: number; episodes: Card[] }[]; nextUp: Card | null }>(`${V}/shows/${id}`, n);
  const [season, setSeason] = useState<number | null>(null);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <div className="skeleton h-72 rounded-[28px]" />;
  const s = data.show;
  const current = data.seasons.find((x) => x.season === (season ?? data.nextUp?.season ?? data.seasons[0]?.season)) ?? data.seasons[0];
  const mark = async (body: { watched: boolean; season?: number }) => {
    await api(`${V}/shows/${id}/watched`, { method: "POST", body });
    setN((x) => x + 1);
  };
  return (
    <>
      <header className="relative mb-6 overflow-hidden rounded-[28px] bg-panel text-white">
        {s.hasBackdrop && <img src={showArt(id, "backdrop")} alt="" className="absolute inset-0 size-full object-cover opacity-60" />}
        <span className="absolute inset-0 bg-gradient-to-r from-black/90 via-black/50 to-black/10" />
        <div className="relative flex flex-col gap-6 p-6 sm:flex-row sm:items-end sm:p-8">
          <span className="w-36 flex-none overflow-hidden rounded-2xl bg-white/10 shadow-xl sm:w-44">{s.hasPoster ? <img src={showArt(id, "poster")} alt="" className="aspect-[2/3] w-full object-cover" /> : <span className="grid aspect-[2/3] place-items-center"><Icon name="tv" size={36} /></span>}</span>
          <div className="min-w-0">
            <h2 className="font-display text-3xl font-extrabold tracking-tight sm:text-4xl">{s.title}</h2>
            <p className="mt-1 text-sm text-white/65">{[s.year, data.contentRating, genresOf(s).join(", "), `${s.episodes} episodes`].filter(Boolean).join(" · ")}</p>
            {data.plot && <p className="mt-3 max-w-2xl text-[14.5px] text-white/85">{data.plot}</p>}
            <div className="mt-4 flex flex-wrap gap-2">
              {data.nextUp && <button type="button" className="btn bg-white text-black" onClick={() => onPlay(data.nextUp!)}><Icon name="play" size={16} /> {data.nextUp.position > 30 ? "Resume" : "Play"} {episodeLabel(data.nextUp)}</button>}
              <button type="button" className="btn btn-on-dark" onClick={() => void mark({ watched: s.watched < s.episodes })}><Icon name="check" size={16} /> {s.watched < s.episodes ? "Mark all watched" : "Mark all unwatched"}</button>
            </div>
          </div>
        </div>
      </header>
      {data.seasons.length > 1 && (
        <div className="seg mb-4" role="tablist">{data.seasons.map((x) => <button key={x.season} type="button" role="tab" aria-selected={current?.season === x.season} onClick={() => setSeason(x.season)}>{x.season === 0 ? "Specials" : `Season ${x.season}`}</button>)}</div>
      )}
      <ol className="space-y-2">
        {current?.episodes.map((e) => (
          <li key={e.id} className="card flex flex-col gap-4 p-3! sm:flex-row sm:items-center">
            <button type="button" onClick={() => onPlay(e)} className="group relative aspect-video w-full flex-none overflow-hidden rounded-2xl bg-[var(--surface-3)] sm:w-56" aria-label={`Play ${e.title}`}>
              {poster(e, "preview") ? <img src={poster(e, "preview")!} alt="" loading="lazy" className="size-full object-cover" />
                : s.hasBackdrop ? <img src={showArt(id, "backdrop")} alt="" loading="lazy" className="size-full object-cover opacity-80" /> : null}
              <span className="absolute inset-0 grid place-items-center opacity-0 transition group-hover:bg-black/30 group-hover:opacity-100"><span className="grid size-11 place-items-center rounded-full bg-white text-black"><Icon name="play" size={18} /></span></span>
              <Progress c={e} />
            </button>
            <div className="min-w-0 flex-1">
              <p className="font-mono text-xs text-muted">{[episodeLabel(e), runtime(e.duration)].filter(Boolean).join(" · ")}</p>
              <p className="text-[15px] font-semibold text-ink">{e.title}</p>
              {e.plot && <p className="mt-1 line-clamp-2 text-sm text-muted">{e.plot}</p>}
            </div>
            <button type="button" onClick={() => void api(`${V}/details/${e.id}/watched`, { method: "PUT", body: { watched: !e.completed } }).then(() => setN((x) => x + 1))}
              aria-label={e.completed ? "Mark unwatched" : "Mark watched"} className={`grid size-10 flex-none place-items-center rounded-full ${e.completed ? "bg-ink text-white" : "bg-[var(--surface-2)] text-muted hover:text-ink"}`}><Icon name="check" size={17} /></button>
          </li>
        ))}
      </ol>
    </>
  );
}

function MovieView({ id, onPlay, onTogether }: { id: number; onPlay: (c: Card) => void; onTogether: (id: number) => void }) {
  const [n, setN] = useState(0);
  const { data, error } = useData<Details>(`${V}/details/${id}`, n);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <div className="skeleton h-96 rounded-[28px]" />;
  const c = data.item;
  const resume = c.position > 30 && !c.completed;
  return (
    <>
      <header className="relative mb-6 overflow-hidden rounded-[28px] bg-panel text-white">
        {data.hasBackdrop && <img src={backdrop(id)} alt="" className="absolute inset-0 size-full object-cover opacity-55" />}
        <span className="absolute inset-0 bg-gradient-to-r from-black/90 via-black/55 to-black/10" />
        <div className="relative flex flex-col gap-6 p-6 sm:flex-row sm:items-end sm:p-10">
          <span className="w-40 flex-none overflow-hidden rounded-2xl bg-white/10 shadow-2xl sm:w-52">{poster(c, "preview") ? <img src={poster(c, "preview")!} alt="" className="aspect-[2/3] w-full object-cover" /> : <span className="grid aspect-[2/3] place-items-center"><Icon name="app-movies" size={40} /></span>}</span>
          <div className="min-w-0 max-w-2xl">
            {c.kind === "episode" && <a href={`#/movies/show/${c.showId}`} className="text-sm font-semibold text-white/70 hover:underline">{c.showTitle} · {episodeLabel(c)}</a>}
            <h2 className="font-display text-3xl font-extrabold tracking-tight sm:text-5xl">{c.title}</h2>
            {data.tagline && <p className="mt-1 text-[15px] text-white/70 italic">{data.tagline}</p>}
            <p className="mt-2 flex flex-wrap items-center gap-2 text-sm text-white/70">
              {[c.year, runtime(c.duration)].filter(Boolean).join(" · ")}
              {c.contentRating && <span className="rounded border border-white/40 px-1.5 text-xs">{c.contentRating}</span>}
              {data.video.height && <span className="rounded border border-white/40 px-1.5 font-mono text-xs">{data.video.height >= 2000 ? "4K" : data.video.height >= 1000 ? "HD" : "SD"}{data.video.hdr ? " HDR" : ""}</span>}
              {genresOf(c).join(", ")}
            </p>
            {data.plot && <p className="mt-3 text-[15px] leading-relaxed text-white/85">{data.plot}</p>}
            {(data.director || data.cast.length > 0) && <p className="mt-3 text-sm text-white/65">{data.director && <>Directed by <b className="text-white">{data.director}</b>. </>}{data.cast.length > 0 && <>With {data.cast.slice(0, 6).join(", ")}.</>}</p>}
            <div className="mt-5 flex flex-wrap gap-2">
              <button type="button" className="btn bg-white text-black hover:bg-white/90" onClick={() => onPlay(c)}><Icon name="play" size={16} /> {resume ? `Resume · ${runtime((c.duration ?? 0) - c.position)} left` : "Play"}</button>
              <button type="button" className="btn btn-on-dark" aria-pressed={c.favorite} onClick={() => void api(`/v1/media/movies/items/${id}/state`, { method: "PUT", body: { favorite: !c.favorite } }).then(() => setN((x) => x + 1))}><Icon name="bookmark" size={16} /> {c.favorite ? "On watchlist" : "Watchlist"}</button>
              <button type="button" className="btn btn-on-dark" onClick={() => void api(`${V}/details/${id}/watched`, { method: "PUT", body: { watched: !c.completed } }).then(() => setN((x) => x + 1))}><Icon name="check" size={16} /> {c.completed ? "Watched" : "Mark watched"}</button>
              <button type="button" className="btn btn-on-dark" onClick={() => onTogether(id)}><Icon name="users" size={16} /> Watch together</button>
            </div>
          </div>
        </div>
      </header>
      <section className="mb-8 grid gap-4 sm:grid-cols-3">
        <div className="card"><p className="text-xs text-muted">Picture</p><p className="mt-1 text-[14px] font-semibold text-ink">{[data.video.videoCodec?.toUpperCase(), data.video.width && `${data.video.width}×${data.video.height}`, data.video.hdr && "HDR"].filter(Boolean).join(" · ") || "Unknown"}</p></div>
        <div className="card"><p className="text-xs text-muted">Sound</p><p className="mt-1 text-[14px] font-semibold text-ink">{data.audioTracks.length ? data.audioTracks.map((t) => t.language ?? t.codec).filter(Boolean).slice(0, 4).join(", ") : data.video.audioCodec?.toUpperCase() ?? "Unknown"}</p></div>
        <div className="card"><p className="text-xs text-muted">Subtitles</p><p className="mt-1 text-[14px] font-semibold text-ink">{data.subtitles.length ? data.subtitles.map((s) => s.label).slice(0, 5).join(", ") : "None"}</p></div>
      </section>
      {data.collectionItems.length > 0 && <Row title={`More in ${c.collection}`}>{data.collectionItems.map((x) => <div key={x.id} className="w-36 flex-none sm:w-40"><PosterCard c={x} onOpen={(y) => { location.hash = `#/movies/movie/${y.id}`; }} /></div>)}</Row>}
    </>
  );
}

function CollectionsView({ onOpen }: { onOpen: (c: Card) => void }) {
  const { data, error } = useData<{ name: string; items: Card[] }[]>(`${V}/collections`);
  return (
    <>
      <h2 className="mb-4 font-display text-2xl font-bold tracking-tight text-ink">Collections</h2>
      {error && <Notice tone="error">{error}</Notice>}
      {data?.length === 0 && <EmptyState icon="layers" title="No collections yet">Collections come from the &lt;set&gt; in your movies' .nfo files, for example a film series.</EmptyState>}
      {data?.map((g) => <Row key={g.name} title={g.name}>{g.items.map((c) => <div key={c.id} className="w-36 flex-none sm:w-40"><PosterCard c={c} onOpen={onOpen} /></div>)}</Row>)}
    </>
  );
}

function LimitsDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [data, setData] = useState<{ users?: { id: number; username: string; maxAge: number | null; blockUnrated: boolean }[] } | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const load = () => void api<typeof data>(`${V}/limits`).then(setData, (e: unknown) => setMsg(errorMessage(e)));
  useEffect(() => {
    if (open) load();
  }, [open]);
  const set = async (userId: number, maxAge: number | null, blockUnrated: boolean) => {
    try {
      await api(`${V}/limits`, { method: "PUT", body: { userId, maxAge, blockUnrated } });
      load();
    } catch (e) {
      setMsg(errorMessage(e));
    }
  };
  const me = useAuth((s) => s.user?.username);
  return (
    <Modal open={open} onClose={onClose} title="Age limits" subtitle="Hide movies and shows rated above an age for an account. Ratings come from .nfo files (for example PG-13 or TV-MA)." width={560}>
      {msg && <Notice tone="error">{msg}</Notice>}
      {!isAdmin ? <Notice tone="info">Only an administrator can set age limits.</Notice> : (
        <ul className="divide-y divide-line">
          {data?.users?.filter((u) => u.username !== me).map((u) => (
            <li key={u.id} className="flex flex-wrap items-center gap-3 py-2.5">
              <span className="min-w-0 flex-1 text-[14px] font-semibold text-ink">{u.username}</span>
              <select value={u.maxAge ?? ""} onChange={(e) => void set(u.id, e.target.value === "" ? null : Number(e.target.value), u.blockUnrated)} aria-label={`Age limit for ${u.username}`} className="rounded-xl border border-line bg-surface px-2.5 py-1.5 text-[13px]">
                <option value="">No limit</option>{[0, 7, 8, 12, 13, 14, 16, 17].map((a) => <option key={a} value={a}>Up to {a === 0 ? "all ages" : `${a}+`}</option>)}
              </select>
              <label className="flex items-center gap-1.5 text-xs text-muted"><input type="checkbox" className="size-4 accent-teal" checked={u.blockUnrated} disabled={u.maxAge === null} onChange={(e) => void set(u.id, u.maxAge, e.target.checked)} /> Hide unrated</label>
            </li>
          ))}
        </ul>
      )}
    </Modal>
  );
}

export function Movies() {
  const rest = useRouteRest();
  const [first = "", second] = rest.split("/").filter(Boolean);
  const section = (["movies", "shows", "show", "movie", "watchlist", "collections", "together"].includes(first) ? first : "home") as Section;
  const library = useLibrary("movies");
  const [playing, setPlaying] = useState<{ id: number; room: string | null } | null>(null);
  const [search, setSearch] = useState("");
  const [q, setQ] = useState("");
  const [limits, setLimits] = useState(false);
  const [room, setRoom] = useState<{ code: string; id: number } | null>(null);
  useEffect(() => {
    const t = window.setTimeout(() => setQ(search.trim()), 300);
    return () => window.clearTimeout(t);
  }, [search]);
  // Joining from a shared watch-together link.
  useEffect(() => {
    if (section === "together" && second) {
      const [code, item] = second.split("-");
      if (code && item) setPlaying({ id: Number(item), room: code });
    }
  }, [section, second]);

  const open = (c: Card) => {
    location.hash = `#/movies/movie/${c.id}`;
  };
  const play = (c: Card) => setPlaying({ id: c.id, room: null });
  const together = async (id: number) => {
    const r = await api<{ room: string }>(`${V}/together`, { method: "POST", body: { itemId: id } });
    setRoom({ code: r.room, id });
  };

  let body: ReactNode;
  if (q) body = <MoviesView key={q} onOpen={open} q={q} />;
  else if (section === "movie" && second) body = <MovieView id={Number(second)} onPlay={play} onTogether={(id) => void together(id)} />;
  else if (section === "show" && second) body = <ShowView id={Number(second)} onPlay={play} />;
  else if (section === "movies") body = <MoviesView onOpen={open} q="" />;
  else if (section === "shows") body = <ShowsView />;
  else if (section === "watchlist") body = <MoviesView onOpen={open} watchlist q="" />;
  else if (section === "collections") body = <CollectionsView onOpen={open} />;
  else body = <HomeView onPlay={play} onOpen={open} onSetup={() => [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Libraries")?.click()} />;

  const shareLink = room ? `${location.origin}${location.pathname}#/movies/together/${room.code}-${room.id}` : "";
  return (
    <div className="native-app-page mt-8 space-y-5 pb-28">
      <header className="flex flex-wrap items-center gap-3">
        <span className={`flex size-12 shrink-0 items-center justify-center rounded-2xl ${nativeApps.movies.tone}`}><Icon name={nativeApps.movies.icon} size={25} /></span>
        <span className="flex items-center gap-2.5"><h1 className="font-display text-3xl font-extrabold tracking-tight sm:text-4xl">Movies</h1><HelpButton topic="movies" /></span>
        <form role="search" className="order-last w-full sm:order-none sm:ml-4 sm:w-auto sm:max-w-md sm:flex-1" onSubmit={(e) => e.preventDefault()}>
          <label className="flex items-center gap-2 rounded-full bg-surface px-4 py-2.5 ring-1 ring-line focus-within:ring-ink">
            <Icon name="search" size={17} className="text-muted" />
            <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Titles, actors, directors…" aria-label="Search movies and shows" className="min-w-0 flex-1 bg-transparent text-[14px] outline-none" />
          </label>
        </form>
        <span className="flex-1" />
        <LibraryManagement model={library} />
        <button type="button" className="btn btn-secondary" onClick={() => setLimits(true)} aria-label="Age limits"><Icon name="shield" size={16} /></button>
      </header>
      <div className="grid items-start gap-5 lg:grid-cols-[220px_minmax(0,1fr)]">
        <nav aria-label="Movies" className="card flex gap-1 overflow-x-auto p-2! [scrollbar-width:none] lg:sticky lg:top-6 lg:flex-col lg:overflow-visible">
          {NAV.map((n) => {
            const active = section === n.id || (n.id === "shows" && section === "show") || (n.id === "movies" && section === "movie");
            return <a key={n.id} href={`#/movies${n.id === "home" ? "" : `/${n.id}`}`} aria-current={active ? "page" : undefined} className={`side-link flex-none ${active ? "active" : ""}`}><Icon name={n.icon} size={17} /> {n.label}</a>;
          })}
        </nav>
        <main className="min-w-0">{body}</main>
      </div>
      {playing && <Player id={playing.id} room={playing.room} onClose={() => { setPlaying(null); if (section === "together") location.hash = "#/movies"; }} onNext={(id) => setPlaying({ id, room: null })} />}
      <LimitsDialog open={limits} onClose={() => setLimits(false)} />
      <Modal open={room !== null} onClose={() => setRoom(null)} title="Watch together" subtitle="Send this link to someone with an account on this server. Play, pause and seeking stay in sync for everyone." width={520}
        footer={<button type="button" className="btn btn-primary" onClick={() => { if (room) setPlaying({ id: room.id, room: room.code }); setRoom(null); }}><Icon name="play" size={16} /> Start watching</button>}>
        <div className="flex gap-2">
          <input readOnly value={shareLink} aria-label="Watch together link" className="min-w-0 flex-1 rounded-xl border border-line bg-surface px-3 py-2 font-mono text-xs" onFocus={(e) => e.currentTarget.select()} />
          <button type="button" className="btn btn-secondary" onClick={() => void navigator.clipboard?.writeText(shareLink)}><Icon name="copy" size={15} /> Copy</button>
        </div>
        <p className="mt-2 text-sm text-muted">Room code <b className="font-mono text-ink">{room?.code}</b></p>
      </Modal>
    </div>
  );
}

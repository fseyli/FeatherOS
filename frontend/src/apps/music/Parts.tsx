import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Icon } from "../../components/icons";
import { Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { cover, favorite, M, time, trackCover, type Playlist, type Prefs, type Rules, type Track } from "./api";
import { enqueue, playTracks, setPrefs, updateTrack, usePlayer } from "./player";

export function Cover({ src, round = false, className = "", icon = "app-music" }: { src: string | null; round?: boolean; className?: string; icon?: "app-music" | "user" | "list" | "wifi" }) {
  return (
    <span className={`block overflow-hidden bg-[var(--surface-3)] ${round ? "rounded-full" : "rounded-[18px]"} ${className}`}>
      {src ? <img src={src} alt="" loading="lazy" className="size-full object-cover transition-transform duration-500 group-hover:scale-[1.04]" /> : <span className="grid size-full place-items-center text-muted"><Icon name={icon} size={28} /></span>}
    </span>
  );
}

export function TrackList({ tracks, showAlbum = true, showCover = true, numbered = false, onChanged, extra }: {
  tracks: Track[];
  showAlbum?: boolean;
  showCover?: boolean;
  numbered?: boolean;
  onChanged?: (t: Track) => void;
  extra?: (t: Track, i: number) => ReactNode;
}) {
  const current = usePlayer((s) => s.queue[s.index]?.id);
  const playing = usePlayer((s) => s.playing);
  const [menu, setMenu] = useState<number | null>(null);
  const [picker, setPicker] = useState<number[] | null>(null);
  const toggleFav = async (t: Track) => {
    await favorite(t.id, !t.favorite);
    const next = { ...t, favorite: !t.favorite };
    onChanged?.(next);
    updateTrack(next);
  };
  if (!tracks.length) return <p className="py-8 text-center text-sm text-muted">No songs here.</p>;
  return (
    <>
      <ol className="divide-y divide-line/60">
        {tracks.map((t, i) => {
          const now = current === t.id;
          return (
            <li key={`${t.id}-${i}`} className={`group flex items-center gap-3 rounded-2xl px-2 py-1.5 ${now ? "bg-[var(--surface-2)]" : "hover:bg-[var(--surface-2)]"}`}>
              <button type="button" onClick={() => playTracks(tracks, i)} className="flex min-w-0 flex-1 items-center gap-3 text-left" aria-label={`Play ${t.title} by ${t.artist}`}>
                {numbered && <span className="w-6 text-right font-mono text-xs text-muted">{now && playing ? "▶" : t.trackNo ?? i + 1}</span>}
                {showCover && <span className="relative size-11 flex-none overflow-hidden rounded-xl bg-[var(--surface-3)]">{trackCover(t) && <img src={trackCover(t)!} alt="" loading="lazy" className="size-full object-cover" />}</span>}
                <span className="min-w-0 flex-1">
                  <span className={`block truncate text-[14px] font-semibold ${now ? "text-ink" : "text-ink"}`}>{t.title}</span>
                  <span className="block truncate text-xs text-muted">{t.artist}{showAlbum ? ` · ${t.album}` : ""}</span>
                </span>
              </button>
              <button type="button" onClick={() => void toggleFav(t)} aria-label={t.favorite ? "Remove from favourites" : "Add to favourites"} className={`grid size-8 place-items-center rounded-full ${t.favorite ? "text-rose" : "text-muted opacity-0 group-hover:opacity-100 focus:opacity-100"}`}>
                <Icon name="heart" size={15} strokeWidth={t.favorite ? 2.6 : 1.8} />
              </button>
              <span className="hidden w-12 text-right font-mono text-xs text-muted sm:block">{time(t.duration)}</span>
              {extra?.(t, i)}
              <div className="relative">
                <button type="button" onClick={() => setMenu(menu === i ? null : i)} aria-label={`More for ${t.title}`} className="grid size-8 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="moreVertical" size={16} /></button>
                {menu === i && (
                  <div className="absolute top-9 right-0 z-30 w-52 overflow-hidden rounded-2xl bg-surface py-1.5 text-[13.5px] shadow-xl ring-1 ring-line" onClick={() => setMenu(null)}>
                    <MenuItem icon="play" label="Play next" onClick={() => enqueue([t], true)} />
                    <MenuItem icon="list" label="Add to queue" onClick={() => enqueue([t])} />
                    <MenuItem icon="plus" label="Add to playlist" onClick={() => setPicker([t.id])} />
                    {t.albumId && <MenuItem icon="album" label="Go to album" onClick={() => { location.hash = `#/music/album/${t.albumId}`; }} />}
                    {t.artistId && <MenuItem icon="user" label="Go to artist" onClick={() => { location.hash = `#/music/artist/${t.artistId}`; }} />}
                    {t.artistId && <MenuItem icon="wifi" label="Artist radio" onClick={() => void api<Track[]>(`${M}/mix/artist/${t.artistId}`).then((mix) => playTracks(mix))} />}
                  </div>
                )}
              </div>
            </li>
          );
        })}
      </ol>
      <PlaylistPicker ids={picker ?? []} open={picker !== null} onClose={() => setPicker(null)} />
    </>
  );
}

function MenuItem({ icon, label, onClick }: { icon: "play" | "list" | "plus" | "album" | "user" | "wifi"; label: string; onClick: () => void }) {
  return <button type="button" onClick={onClick} className="flex w-full items-center gap-3 px-4 py-2 text-left text-ink hover:bg-[var(--surface-2)]"><Icon name={icon} size={16} className="text-muted" /> {label}</button>;
}

export function PlayButtons({ tracks, radioArtist }: { tracks: Track[]; radioArtist?: number }) {
  return (
    <div className="flex flex-wrap gap-2">
      <button type="button" className="btn btn-primary" disabled={!tracks.length} onClick={() => playTracks(tracks)}><Icon name="play" size={16} /> Play</button>
      <button type="button" className="btn btn-secondary" disabled={!tracks.length} onClick={() => playTracks(tracks, Math.floor(Math.random() * tracks.length), true)}><Icon name="shuffle" size={16} /> Shuffle</button>
      {radioArtist && <button type="button" className="btn btn-secondary" onClick={() => void api<Track[]>(`${M}/mix/artist/${radioArtist}`).then((mix) => playTracks(mix))}><Icon name="wifi" size={16} /> Artist radio</button>}
    </div>
  );
}

export function PlaylistPicker({ ids, open, onClose }: { ids: number[]; open: boolean; onClose: () => void }) {
  const [lists, setLists] = useState<Playlist[] | null>(null);
  const [name, setName] = useState("");
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  useEffect(() => {
    if (open) {
      setMsg(null);
      void api<Playlist[]>(`${M}/playlists`).then(setLists, () => setLists([]));
    }
  }, [open]);
  const add = async (p: Playlist) => {
    try {
      await api(`${M}/playlists/${p.id}/items`, { method: "POST", body: { ids } });
      setMsg({ tone: "ok", text: `Added to ${p.name}` });
      window.setTimeout(onClose, 700);
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  };
  const create = async (e: FormEvent) => {
    e.preventDefault();
    try {
      await api(`${M}/playlists`, { method: "POST", body: { name, itemIds: ids } });
      setMsg({ tone: "ok", text: `Playlist “${name.trim()}” created` });
      setName("");
      window.setTimeout(onClose, 700);
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Add to playlist" width={460}>
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
      <form onSubmit={create} className="flex gap-2">
        <label className="field min-w-0 flex-1"><span className="sr-only">New playlist</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="New playlist name" maxLength={100} /></label>
        <button type="submit" className="btn btn-primary self-end" disabled={!name.trim()}><Icon name="plus" size={15} /> Create</button>
      </form>
      <ul className="mt-3 max-h-72 space-y-1 overflow-y-auto">
        {lists?.filter((p) => !p.smart).map((p) => (
          <li key={p.id}><button type="button" onClick={() => void add(p)} className="flex w-full items-center gap-3 rounded-2xl p-2 text-left hover:bg-[var(--surface-2)]">
            <span className="grid size-10 place-items-center rounded-xl bg-ink text-white"><Icon name="list" size={16} /></span>
            <span><span className="block text-[14px] font-semibold text-ink">{p.name}</span><span className="text-xs text-muted">{p.trackCount} songs</span></span>
          </button></li>
        ))}
      </ul>
    </Modal>
  );
}

const RULE_FIELDS: { field: string; label: string; kind: "text" | "number" | "bool" }[] = [
  { field: "genre", label: "Genre is", kind: "text" },
  { field: "artist", label: "Artist contains", kind: "text" },
  { field: "album", label: "Album contains", kind: "text" },
  { field: "title", label: "Title contains", kind: "text" },
  { field: "yearFrom", label: "Year from", kind: "number" },
  { field: "yearTo", label: "Year to", kind: "number" },
  { field: "rating", label: "My rating at least", kind: "number" },
  { field: "favorite", label: "Is a favourite", kind: "bool" },
  { field: "playsAtLeast", label: "Played at least (times)", kind: "number" },
  { field: "playsAtMost", label: "Played at most (times)", kind: "number" },
  { field: "notPlayedDays", label: "Not played in (days)", kind: "number" },
  { field: "addedDays", label: "Added in the last (days)", kind: "number" },
];

export function PlaylistEditor({ open, smart, playlist, onClose, onSaved }: { open: boolean; smart: boolean; playlist?: (Playlist & { rules?: Rules | null }) | null; onClose: () => void; onSaved: (id: number) => void }) {
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [shared, setShared] = useState(false);
  const [rules, setRules] = useState<Rules>({ match: "all", rules: [{ field: "genre", value: "" }], sort: "random", limit: 100 });
  const [error, setError] = useState<string | null>(null);
  const isSmart = playlist ? playlist.smart : smart;
  useEffect(() => {
    if (!open) return;
    setName(playlist?.name ?? "");
    setDescription(playlist?.description ?? "");
    setShared(playlist?.shared ?? false);
    setRules(playlist?.rules ?? { match: "all", rules: [{ field: "genre", value: "" }], sort: "random", limit: 100 });
    setError(null);
  }, [open, playlist]);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    try {
      const body = { name, description, shared, ...(isSmart ? { rules } : {}) };
      if (playlist) {
        await api(`${M}/playlists/${playlist.id}`, { method: "PUT", body });
        onSaved(playlist.id);
      } else {
        const r = await api<{ id: number }>(`${M}/playlists`, { method: "POST", body });
        onSaved(r.id);
      }
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <Modal open={open} onClose={onClose} title={playlist ? "Edit playlist" : isSmart ? "New smart playlist" : "New playlist"} subtitle={isSmart ? "Songs that match the rules are picked each time you open it." : undefined} width={600}>
      <form onSubmit={save} className="flex flex-col gap-3">
        {error && <Notice tone="error">{error}</Notice>}
        <label className="field">Name<input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} required autoFocus /></label>
        <label className="field">Description<input value={description} onChange={(e) => setDescription(e.target.value)} maxLength={2000} /></label>
        <label className="flex items-center gap-2.5 text-[13px]"><input type="checkbox" className="size-4 accent-teal" checked={shared} onChange={(e) => setShared(e.target.checked)} /> Visible to everyone on this server</label>
        {isSmart && (
          <fieldset className="flex flex-col gap-2">
            <legend className="mb-2 flex flex-wrap items-center gap-2 text-[13px] font-semibold">Songs matching
              <select value={rules.match} onChange={(e) => setRules({ ...rules, match: e.target.value as "all" | "any" })} className="rounded-lg border border-line bg-surface px-2 py-1"><option value="all">all rules</option><option value="any">any rule</option></select>
              · order <select value={rules.sort ?? "random"} onChange={(e) => setRules({ ...rules, sort: e.target.value })} className="rounded-lg border border-line bg-surface px-2 py-1"><option value="random">random</option><option value="played">most played</option><option value="added">recently added</option><option value="album">by album</option><option value="title">by title</option></select>
              · up to <input type="number" min={1} max={5000} value={rules.limit ?? 100} onChange={(e) => setRules({ ...rules, limit: Number(e.target.value) })} className="w-20 rounded-lg border border-line bg-surface px-2 py-1" /> songs
            </legend>
            {rules.rules.map((r, i) => {
              const def = RULE_FIELDS.find((f) => f.field === r.field) ?? RULE_FIELDS[0]!;
              const change = (next: Partial<typeof r>) => setRules({ ...rules, rules: rules.rules.map((x, j) => (j === i ? { ...x, ...next } : x)) });
              return (
                <div key={i} className="flex flex-wrap items-end gap-2 rounded-2xl bg-[var(--surface-2)] p-2.5">
                  <select value={r.field} aria-label="Rule" onChange={(e) => { const d = RULE_FIELDS.find((f) => f.field === e.target.value)!; change({ field: d.field, value: d.kind === "bool" ? true : d.kind === "number" ? 1 : "" }); }} className="min-w-40 flex-1 rounded-xl border border-line bg-surface px-2.5 py-2 text-[13px]">
                    {RULE_FIELDS.map((f) => <option key={f.field} value={f.field}>{f.label}</option>)}
                  </select>
                  {def.kind === "text" && <input value={String(r.value)} onChange={(e) => change({ value: e.target.value })} required aria-label="Value" className="min-w-32 flex-1 rounded-xl border border-line bg-surface px-2.5 py-2 text-[13px]" />}
                  {def.kind === "number" && <input type="number" value={Number(r.value)} onChange={(e) => change({ value: Number(e.target.value) })} aria-label="Value" className="w-28 rounded-xl border border-line bg-surface px-2.5 py-2 text-[13px]" />}
                  {def.kind === "bool" && <select value={String(r.value)} onChange={(e) => change({ value: e.target.value === "true" })} aria-label="Value" className="rounded-xl border border-line bg-surface px-2.5 py-2 text-[13px]"><option value="true">Yes</option><option value="false">No</option></select>}
                  <button type="button" onClick={() => setRules({ ...rules, rules: rules.rules.filter((_, j) => j !== i) })} aria-label="Remove rule" className="grid size-9 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="close" size={15} /></button>
                </div>
              );
            })}
            {rules.rules.length < 12 && <button type="button" className="btn btn-secondary self-start" onClick={() => setRules({ ...rules, rules: [...rules.rules, { field: "artist", value: "" }] })}><Icon name="plus" size={15} /> Add rule</button>}
          </fieldset>
        )}
        <button type="submit" className="btn btn-primary self-end" disabled={!name.trim() || (isSmart && !rules.rules.length)}>{playlist ? "Save" : "Create playlist"}</button>
      </form>
    </Modal>
  );
}

export function ImportDialog({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: (id: number) => void }) {
  const [name, setName] = useState("");
  const [content, setContent] = useState("");
  const [result, setResult] = useState<{ matched: number; missing: string[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    try {
      const r = await api<{ id: number; matched: number; missing: string[] }>(`${M}/playlists/import`, { method: "POST", body: { name, content } });
      setResult(r);
      onDone(r.id);
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <Modal open={open} onClose={() => { setResult(null); onClose(); }} title="Import a playlist" subtitle="An .m3u or .m3u8 file. Songs are matched by file path, then by artist and title." width={520}>
      {error && <Notice tone="error">{error}</Notice>}
      {result ? (
        <div className="space-y-2">
          <Notice tone="ok">{result.matched} song{result.matched === 1 ? "" : "s"} matched.</Notice>
          {result.missing.length > 0 && <><p className="text-sm text-muted">Not found in your libraries:</p><ul className="max-h-40 overflow-y-auto font-mono text-xs text-muted">{result.missing.map((m) => <li key={m} className="truncate">{m}</li>)}</ul></>}
        </div>
      ) : (
        <form onSubmit={submit} className="flex flex-col gap-3">
          <label className="field">Playlist name<input value={name} onChange={(e) => setName(e.target.value)} required maxLength={100} /></label>
          <label className="field">File<input type="file" accept=".m3u,.m3u8,audio/x-mpegurl" onChange={async (e) => { const f = e.target.files?.[0]; if (f) { setContent(await f.text()); if (!name) setName(f.name.replace(/\.m3u8?$/i, "")); } }} /></label>
          <button type="submit" className="btn btn-primary self-end" disabled={!content || !name.trim()}>Import</button>
        </form>
      )}
    </Modal>
  );
}

interface AppPassword { id: number; name: string; createdAt: number; lastUsedAt: number | null }

export function MusicSettings({ open, onClose }: { open: boolean; onClose: () => void }) {
  const prefs = usePlayer((s) => s.prefs);
  const [draft, setDraft] = useState<Prefs>(prefs);
  const [list, setList] = useState<AppPassword[]>([]);
  const [name, setName] = useState("");
  const [fresh, setFresh] = useState<{ username: string; password: string } | null>(null);
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const load = () => void api<AppPassword[]>(`${M}/app-passwords`).then(setList, () => {});
  useEffect(() => {
    if (open) {
      setDraft(usePlayer.getState().prefs);
      setFresh(null);
      setMsg(null);
      load();
    }
  }, [open]);
  const save = async () => {
    try {
      const p = await api<Prefs>(`${M}/prefs`, { method: "PUT", body: draft });
      setPrefs(p);
      setMsg({ tone: "ok", text: "Playback settings saved." });
    } catch (e) {
      setMsg({ tone: "error", text: errorMessage(e) });
    }
  };
  const create = async (e: FormEvent) => {
    e.preventDefault();
    try {
      setFresh(await api<{ username: string; password: string }>(`${M}/app-passwords`, { method: "POST", body: { name } }));
      setName("");
      load();
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Music settings" width={600}>
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
      <section className="grid gap-3 sm:grid-cols-2">
        <label className="field">Volume levelling (ReplayGain)
          <select value={draft.replayGain} onChange={(e) => setDraft({ ...draft, replayGain: e.target.value as Prefs["replayGain"] })}>
            <option value="album">By album (keeps an album's dynamics)</option><option value="track">By track</option><option value="off">Off</option>
          </select>
        </label>
        <label className="field">Crossfade · {draft.crossfade ? `${draft.crossfade} s` : "off (gapless)"}
          <input type="range" min={0} max={12} step={1} value={draft.crossfade} onChange={(e) => setDraft({ ...draft, crossfade: Number(e.target.value) })} className="accent-ink" />
        </label>
        <button type="button" className="btn btn-primary justify-self-start" onClick={() => void save()}>Save</button>
      </section>
      <section className="mt-6 border-t border-line pt-5">
        <h3 className="text-[15px] font-bold text-ink">Use other music apps</h3>
        <p className="mt-1 text-sm text-muted">Apps that speak Subsonic (Symfonium, Feishin, DSub, Substreamer, play:Sub) can play your library. Make an app password for each app; your account password is never used.</p>
        <p className="mt-2 rounded-xl bg-[var(--surface-2)] px-3 py-2 font-mono text-xs">Server address: {location.origin}</p>
        {fresh && <Notice tone="ok">Username <b className="font-mono">{fresh.username}</b>, password <b className="font-mono select-all">{fresh.password}</b>. Copy it now; it is not shown again.</Notice>}
        <form onSubmit={create} className="mt-3 flex gap-2">
          <label className="field min-w-0 flex-1"><span className="sr-only">App name</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="App name, e.g. Symfonium on my phone" maxLength={60} /></label>
          <button type="submit" className="btn btn-secondary self-end" disabled={!name.trim()}><Icon name="key" size={15} /> Create</button>
        </form>
        <ul className="mt-2 divide-y divide-line">
          {list.map((p) => (
            <li key={p.id} className="flex items-center gap-3 py-2 text-[13.5px]">
              <span className="min-w-0 flex-1"><span className="block font-semibold text-ink">{p.name}</span><span className="text-xs text-muted">Last used {p.lastUsedAt ? new Date(p.lastUsedAt * 1000).toLocaleDateString() : "never"}</span></span>
              <button type="button" className="btn btn-secondary" onClick={() => void api(`${M}/app-passwords/${p.id}`, { method: "DELETE" }).then(load)}>Revoke</button>
            </li>
          ))}
        </ul>
      </section>
    </Modal>
  );
}

export { cover };

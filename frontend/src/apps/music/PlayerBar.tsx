import { handOffMusic } from "../../components/Handoff";
import { AnimatePresence, motion } from "framer-motion";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../../components/icons";
import { api } from "../../lib/api";
import { favorite, M, time, trackCover, type Track } from "./api";
import { cycleRepeat, jump, move, removeAt, restore, seek, setVolume, skip, toggle, toggleMute, toggleShuffle, updateTrack, usePlayer } from "./player";

/** Average colour of the cover, for the Now Playing background. */
function useCoverColour(src: string | null) {
  const [colour, setColour] = useState("rgb(23,23,22)");
  useEffect(() => {
    if (!src) {
      setColour("rgb(23,23,22)");
      return;
    }
    const img = new Image();
    img.onload = () => {
      const c = document.createElement("canvas");
      c.width = c.height = 16;
      const g = c.getContext("2d");
      if (!g) return;
      g.drawImage(img, 0, 0, 16, 16);
      const d = g.getImageData(0, 0, 16, 16).data;
      let r = 0, gr = 0, b = 0;
      for (let i = 0; i < d.length; i += 4) {
        r += d[i]!;
        gr += d[i + 1]!;
        b += d[i + 2]!;
      }
      const n = d.length / 4;
      // Darken so white text stays readable.
      setColour(`rgb(${Math.round((r / n) * 0.45)},${Math.round((gr / n) * 0.45)},${Math.round((b / n) * 0.45)})`);
    };
    img.src = src;
  }, [src]);
  return colour;
}

function Seek({ dark = false }: { dark?: boolean }) {
  const position = usePlayer((s) => s.position);
  const duration = usePlayer((s) => s.duration);
  const [drag, setDrag] = useState<number | null>(null);
  const value = drag ?? position;
  return (
    <div className="flex items-center gap-2.5">
      <span className={`w-10 text-right font-mono text-[11px] ${dark ? "text-white/60" : "text-muted"}`}>{time(value)}</span>
      <input type="range" min={0} max={duration || 1} step={0.5} value={Math.min(value, duration || 1)} aria-label="Position"
        onChange={(e) => setDrag(Number(e.target.value))} onPointerUp={() => { if (drag !== null) seek(drag); setDrag(null); }} onKeyUp={() => { if (drag !== null) seek(drag); setDrag(null); }}
        className={`h-1 min-w-0 flex-1 ${dark ? "accent-white" : "accent-ink"}`} />
      <span className={`w-10 font-mono text-[11px] ${dark ? "text-white/60" : "text-muted"}`}>{time(duration)}</span>
    </div>
  );
}

function Controls({ big = false }: { big?: boolean }) {
  const playing = usePlayer((s) => s.playing);
  const repeat = usePlayer((s) => s.repeat);
  const shuffled = usePlayer((s) => s.original !== null);
  const station = usePlayer((s) => s.station);
  const size = big ? 22 : 18;
  const btn = `grid place-items-center rounded-full transition-colors ${big ? "size-12" : "size-9"}`;
  return (
    <div className="flex items-center justify-center gap-1">
      {!station && <button type="button" onClick={toggleShuffle} aria-pressed={shuffled} aria-label="Shuffle" className={`${btn} ${shuffled ? "text-current" : "opacity-50 hover:opacity-100"}`}><Icon name="shuffle" size={size - 2} /></button>}
      {!station && <button type="button" onClick={() => skip(-1)} aria-label="Previous" className={`${btn} hover:bg-current/10`}><Icon name="chevronLeft" size={size + 4} /></button>}
      <button type="button" onClick={toggle} aria-label={playing ? "Pause" : "Play"} className={`grid place-items-center rounded-full ${big ? "size-16 bg-white text-black" : "size-10 bg-ink text-white"}`}>
        <Icon name={playing ? "pause" : "play"} size={big ? 26 : 18} />
      </button>
      {!station && <button type="button" onClick={() => skip(1)} aria-label="Next" className={`${btn} hover:bg-current/10`}><Icon name="chevronRight" size={size + 4} /></button>}
      {!station && (
        <button type="button" onClick={cycleRepeat} aria-label={`Repeat: ${repeat}`} className={`${btn} relative ${repeat !== "off" ? "" : "opacity-50 hover:opacity-100"}`}>
          <Icon name="repeat" size={size - 2} />{repeat === "one" && <span className="absolute -top-0.5 right-1 text-[9px] font-bold">1</span>}
        </button>
      )}
      {!station && (
        <button
          type="button"
          aria-label="Continue on another device"
          title="Continue on another device"
          onClick={() => void handOffMusic().then((ok) => ok && usePlayer.getState().playing && toggle())}
          className={`${btn} opacity-50 hover:opacity-100`}
        >
          <Icon name="send" size={size - 2} />
        </button>
      )}
    </div>
  );
}

function Lyrics({ track }: { track: Track }) {
  const [data, setData] = useState<{ synced: { time: number; text: string }[] | null; plain: string | null } | null>(null);
  const position = usePlayer((s) => s.position);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    setData(null);
    void api<typeof data>(`${M}/tracks/${track.id}/lyrics`).then(setData, () => setData({ synced: null, plain: null }));
  }, [track.id]);
  const current = data?.synced ? data.synced.findLastIndex((l) => l.time <= position + 0.2) : -1;
  useEffect(() => {
    box.current?.querySelector(`[data-line="${current}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, [current]);
  if (!data) return <p className="text-white/50">Loading lyrics…</p>;
  if (!data.synced && !data.plain) return <p className="text-white/55">No lyrics for this song. Put a .lrc file with the same name next to the track to add them.</p>;
  if (!data.synced) return <p className="whitespace-pre-line text-lg leading-relaxed text-white/85">{data.plain}</p>;
  return (
    <div ref={box} className="space-y-3">
      {data.synced.map((l, i) => (
        <button key={i} type="button" data-line={i} onClick={() => seek(l.time)}
          className={`block text-left font-display text-2xl leading-snug font-bold transition-all duration-300 ${i === current ? "scale-[1.02] text-white" : i < current ? "text-white/35" : "text-white/55 hover:text-white/80"}`}>{l.text || "♪"}</button>
      ))}
    </div>
  );
}

function NowPlaying({ onClose }: { onClose: () => void }) {
  const queue = usePlayer((s) => s.queue);
  const index = usePlayer((s) => s.index);
  const station = usePlayer((s) => s.station);
  const track = queue[index] ?? null;
  const art = track ? trackCover(track, "preview") : null;
  const colour = useCoverColour(art);
  const [panel, setPanel] = useState<"lyrics" | "queue">("lyrics");
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);
  return createPortal(
    <motion.div role="dialog" aria-modal="true" aria-label="Now playing" className="fixed inset-0 z-[65] overflow-y-auto text-white"
      style={{ background: `radial-gradient(120% 90% at 20% 10%, ${colour}, #0b0b0b 70%)` }}
      initial={{ y: 40, opacity: 0 }} animate={{ y: 0, opacity: 1 }} exit={{ y: 40, opacity: 0 }} transition={{ duration: 0.25 }}>
      <div className="mx-auto flex min-h-full max-w-6xl flex-col gap-8 p-5 sm:p-10 lg:flex-row lg:items-center">
        <button type="button" onClick={onClose} aria-label="Close" className="absolute top-4 left-4 grid size-10 place-items-center rounded-full bg-white/10 hover:bg-white/20"><Icon name="chevronDown" size={20} /></button>
        <div className="flex flex-col items-center gap-6 lg:w-[44%]">
          <div className="aspect-square w-full max-w-[420px] overflow-hidden rounded-[28px] bg-white/8 shadow-2xl">
            {art ? <img src={art} alt="" className="size-full object-cover" /> : <span className="grid size-full place-items-center text-white/40"><Icon name={station ? "radio" : "app-music"} size={80} /></span>}
          </div>
          <div className="w-full max-w-[420px] text-center">
            <h2 className="truncate font-display text-2xl font-bold">{station?.name ?? track?.title ?? "Nothing playing"}</h2>
            <p className="truncate text-white/65">{station ? "Internet radio" : track ? `${track.artist} · ${track.album}` : ""}</p>
          </div>
          {!station && <div className="w-full max-w-[420px]"><Seek dark /></div>}
          <Controls big />
        </div>
        {!station && track && (
          <div className="min-w-0 flex-1 lg:max-h-[80vh]">
            <div className="seg seg-dark mb-5" role="tablist">
              <button type="button" role="tab" aria-selected={panel === "lyrics"} onClick={() => setPanel("lyrics")}>Lyrics</button>
              <button type="button" role="tab" aria-selected={panel === "queue"} onClick={() => setPanel("queue")}>Up next · {queue.length - index - 1}</button>
            </div>
            <div className="max-h-[60vh] overflow-y-auto pr-2 [scrollbar-width:thin]">
              {panel === "lyrics" ? <Lyrics track={track} /> : (
                <ol className="space-y-1">
                  {queue.map((t, i) => (
                    <li key={`${t.id}-${i}`} className={`group flex items-center gap-3 rounded-xl px-2 py-1.5 ${i === index ? "bg-white/12" : "hover:bg-white/6"}`}>
                      <button type="button" onClick={() => jump(i)} className="flex min-w-0 flex-1 items-center gap-3 text-left">
                        <span className="size-10 flex-none overflow-hidden rounded-lg bg-white/8">{trackCover(t) && <img src={trackCover(t)!} alt="" className="size-full object-cover" />}</span>
                        <span className="min-w-0"><span className="block truncate text-sm font-semibold">{t.title}</span><span className="block truncate text-xs text-white/55">{t.artist}</span></span>
                      </button>
                      <span className="font-mono text-xs text-white/45">{time(t.duration)}</span>
                      {i !== index && (
                        <span className="flex opacity-0 group-hover:opacity-100 focus-within:opacity-100">
                          <button type="button" onClick={() => move(i, i - 1)} aria-label="Move up" className="grid size-7 place-items-center rounded-full hover:bg-white/12"><Icon name="chevronUp" size={14} /></button>
                          <button type="button" onClick={() => move(i, i + 1)} aria-label="Move down" className="grid size-7 place-items-center rounded-full hover:bg-white/12"><Icon name="chevronDown" size={14} /></button>
                          <button type="button" onClick={() => removeAt(i)} aria-label="Remove from queue" className="grid size-7 place-items-center rounded-full hover:bg-white/12"><Icon name="close" size={14} /></button>
                        </span>
                      )}
                    </li>
                  ))}
                </ol>
              )}
            </div>
          </div>
        )}
      </div>
    </motion.div>,
    document.body,
  );
}

/** Mini player shown on every Feather page while there is something to play. */
export function PlayerBar() {
  const queue = usePlayer((s) => s.queue);
  const index = usePlayer((s) => s.index);
  const station = usePlayer((s) => s.station);
  const volume = usePlayer((s) => s.volume);
  const muted = usePlayer((s) => s.muted);
  const error = usePlayer((s) => s.error);
  const open = usePlayer((s) => s.nowPlayingOpen);
  const track = queue[index] ?? null;
  useEffect(() => void restore(), []);
  if (!track && !station) return null;
  const art = track ? trackCover(track) : null;
  return (
    <>
      <div className="fixed inset-x-2 bottom-2 z-40 mx-auto max-w-5xl rounded-[22px] bg-surface/95 p-2 shadow-[0_10px_40px_-12px_rgba(0,0,0,0.35)] ring-1 ring-line backdrop-blur-md sm:inset-x-4 sm:bottom-4">
        <div className="flex items-center gap-3">
          <button type="button" onClick={() => usePlayer.setState({ nowPlayingOpen: true })} className="flex min-w-0 flex-1 items-center gap-3 text-left sm:flex-none sm:w-64" aria-label="Open now playing">
            <span className="size-12 flex-none overflow-hidden rounded-xl bg-[var(--surface-3)]">
              {art ? <img src={art} alt="" className="size-full object-cover" /> : <span className="grid size-full place-items-center text-muted"><Icon name={station ? "radio" : "app-music"} size={20} /></span>}
            </span>
            <span className="min-w-0">
              <span className="block truncate text-[13.5px] font-semibold text-ink">{station?.name ?? track?.title}</span>
              <span className="block truncate text-xs text-muted">{station ? "Internet radio" : track?.artist}</span>
            </span>
          </button>
          {track && !station && (
            <button type="button" aria-label={track.favorite ? "Remove from favourites" : "Add to favourites"} onClick={() => { void favorite(track.id, !track.favorite); updateTrack({ ...track, favorite: !track.favorite }); }}
              className={`hidden size-9 place-items-center rounded-full sm:grid ${track.favorite ? "text-rose" : "text-muted hover:text-ink"}`}><Icon name="heart" size={17} strokeWidth={track.favorite ? 2.6 : 1.8} /></button>
          )}
          <div className="flex flex-col gap-1 sm:min-w-0 sm:flex-1">
            <Controls />
            {!station && <div className="hidden sm:block"><Seek /></div>}
          </div>
          <div className="hidden items-center gap-1 md:flex">
            <button type="button" onClick={toggleMute} aria-label={muted ? "Unmute" : "Mute"} className="grid size-9 place-items-center rounded-full text-muted hover:text-ink"><Icon name={muted || volume === 0 ? "volumeOff" : "volume"} size={17} /></button>
            <input type="range" min={0} max={1} step={0.01} value={muted ? 0 : volume} onChange={(e) => setVolume(Number(e.target.value))} aria-label="Volume" className="w-24 accent-ink" />
            <button type="button" onClick={() => usePlayer.setState({ nowPlayingOpen: true })} aria-label="Lyrics and queue" className="grid size-9 place-items-center rounded-full text-muted hover:text-ink"><Icon name="list" size={17} /></button>
          </div>
        </div>
        {error && <p role="alert" className="mt-1 px-2 text-xs text-rose">{error}</p>}
      </div>
      <AnimatePresence>{open && <NowPlaying onClose={() => usePlayer.setState({ nowPlayingOpen: false })} />}</AnimatePresence>
    </>
  );
}

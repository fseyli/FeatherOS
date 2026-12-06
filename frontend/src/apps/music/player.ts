/**
 * Feather Music player engine. Two audio elements alternate so the next track
 * is already loaded and starts on time (gapless to within a few
 * milliseconds), or fades in over the current one when crossfade is on.
 * Both run through Web Audio gain nodes for ReplayGain volume levelling.
 * The engine lives outside React, so music keeps playing across Feather.
 */
import { create } from "zustand";
import { api } from "../../lib/api";
import { M, trackCover, trackSrc, type Prefs, type Station, type Track } from "./api";

type Repeat = "off" | "all" | "one";

interface PlayerState {
  queue: Track[];
  index: number;
  /** Original order, kept while shuffle is on. */
  original: Track[] | null;
  playing: boolean;
  position: number;
  duration: number;
  volume: number;
  muted: boolean;
  repeat: Repeat;
  station: Station | null;
  prefs: Prefs;
  error: string | null;
  nowPlayingOpen: boolean;
}

const saved = (k: string, d: string) => localStorage.getItem(`music-${k}`) ?? d;

export const usePlayer = create<PlayerState>(() => ({
  queue: [],
  index: 0,
  original: null,
  playing: false,
  position: 0,
  duration: 0,
  volume: Number(saved("volume", "0.9")),
  muted: false,
  repeat: saved("repeat", "off") as Repeat,
  station: null,
  prefs: { replayGain: "album", crossfade: 0 },
  error: null,
  nowPlayingOpen: false,
}));

const set = usePlayer.setState;
const get = usePlayer.getState;

interface Deck {
  el: HTMLAudioElement;
  gain: GainNode | null;
  track: Track | null;
}

/** Autoplay blocks are not errors worth showing: the person just presses play. */
function playFailed(e: unknown) {
  if (e instanceof DOMException && e.name === "NotAllowedError") set({ playing: false });
  else if (!(e instanceof DOMException && e.name === "AbortError")) set({ error: "This track could not start. Try again, or check that the file is readable." });
}

let ctx: AudioContext | null = null;
let master: GainNode | null = null;
const decks: Deck[] = [];
let active = 0;
let radio: HTMLAudioElement | null = null;
let rafId = 0;
let handoff = false;
let counted = false;
let listened = 0;
let lastTick = 0;

function makeDeck(): Deck {
  const el = new Audio();
  el.preload = "auto";
  el.crossOrigin = "use-credentials";
  return { el, gain: null, track: null };
}

/** Web Audio is created on the first user action (browser autoplay rules). */
function ensureAudio() {
  if (decks.length === 0) {
    decks.push(makeDeck(), makeDeck());
    for (const d of decks) {
      d.el.addEventListener("ended", () => onEnded(d));
      d.el.addEventListener("error", () => onError(d));
    }
  }
  if (!ctx) {
    try {
      ctx = new AudioContext();
      master = ctx.createGain();
      master.connect(ctx.destination);
      for (const d of decks) {
        const src = ctx.createMediaElementSource(d.el);
        d.gain = ctx.createGain();
        src.connect(d.gain).connect(master);
      }
    } catch {
      ctx = null;
    }
  }
  void ctx?.resume();
  applyVolume();
}

function gainFor(t: Track | null) {
  const mode = get().prefs.replayGain;
  if (!t || mode === "off") return 1;
  const db = (mode === "album" ? t.albumGain ?? t.trackGain : t.trackGain ?? t.albumGain) ?? 0;
  return Math.min(1.6, Math.max(0.1, 10 ** (db / 20)));
}

function applyVolume() {
  const { volume, muted } = get();
  const v = muted ? 0 : volume;
  if (master && ctx) master.gain.setTargetAtTime(v, ctx.currentTime, 0.02);
  else for (const d of decks) d.el.volume = v;
  if (radio) radio.volume = v;
}

function load(deck: Deck, t: Track | null) {
  deck.track = t;
  if (!t) {
    deck.el.removeAttribute("src");
    deck.el.load();
    return;
  }
  const src = trackSrc(t);
  if (!deck.el.src.endsWith(src)) {
    deck.el.src = src;
    deck.el.load();
  }
  if (deck.gain && ctx) deck.gain.gain.setValueAtTime(gainFor(t), ctx.currentTime);
}

function nextIndex(from: number): number | null {
  const { queue, repeat } = get();
  if (repeat === "one") return from;
  if (from + 1 < queue.length) return from + 1;
  return repeat === "all" && queue.length ? 0 : null;
}

function preloadNext() {
  const n = nextIndex(get().index);
  const spare = decks[1 - active];
  if (spare) load(spare, n === null ? null : get().queue[n] ?? null);
}

function mediaSession(t: Track | null) {
  if (!("mediaSession" in navigator)) return;
  if (!t) {
    navigator.mediaSession.metadata = null;
    return;
  }
  const art = trackCover(t, "preview");
  navigator.mediaSession.metadata = new MediaMetadata({ title: t.title, artist: t.artist, album: t.album, artwork: art ? [{ src: art, sizes: "1440x1440", type: "image/jpeg" }] : [] });
}

function startTick() {
  cancelAnimationFrame(rafId);
  const loop = (now: number) => {
    const deck = decks[active];
    if (deck && deck.track) {
      const el = deck.el;
      const dur = Number.isFinite(el.duration) ? el.duration : deck.track.duration ?? 0;
      if (!el.paused) {
        listened += lastTick ? Math.min(1, (now - lastTick) / 1000) : 0;
        if (!counted && (listened >= 30 || (dur > 0 && listened >= dur / 2))) {
          counted = true;
          void api(`${M}/plays`, { method: "POST", body: { itemId: deck.track.id, seconds: listened } }).catch(() => {});
        }
      }
      lastTick = el.paused ? 0 : now;
      set({ position: el.currentTime, duration: dur });
      const fade = get().prefs.crossfade;
      const remaining = dur - el.currentTime;
      // Start the next track early: a few milliseconds for gapless, or the crossfade length.
      const lead = fade > 0 ? fade : 0.05;
      if (!handoff && !el.paused && dur > lead * 2 && remaining <= lead && get().repeat !== "one" && nextIndex(get().index) !== null) {
        handoff = true;
        advance(fade);
      }
      if ("mediaSession" in navigator && dur > 0 && Number.isFinite(el.currentTime)) {
        try {
          navigator.mediaSession.setPositionState({ duration: dur, position: Math.min(el.currentTime, dur), playbackRate: 1 });
        } catch {
          /* position outside duration while switching */
        }
      }
    }
    rafId = requestAnimationFrame(loop);
  };
  rafId = requestAnimationFrame(loop);
}

/** Moves to the next track on the spare deck. */
function advance(fade: number) {
  const n = nextIndex(get().index);
  if (n === null) return;
  const old = decks[active]!;
  active = 1 - active;
  const deck = decks[active]!;
  const t = get().queue[n]!;
  if (deck.track?.id !== t.id) load(deck, t);
  if (fade > 0 && ctx && deck.gain && old.gain) {
    const now = ctx.currentTime;
    deck.gain.gain.setValueAtTime(0.0001, now);
    deck.gain.gain.exponentialRampToValueAtTime(gainFor(t), now + fade);
    old.gain.gain.setValueAtTime(old.gain.gain.value || 1, now);
    old.gain.gain.linearRampToValueAtTime(0.0001, now + fade);
    window.setTimeout(() => old.el.pause(), fade * 1000 + 100);
  }
  void deck.el.play().catch(playFailed);
  began(n);
}

function began(index: number) {
  set({ index, playing: true, error: null });
  counted = false;
  listened = 0;
  handoff = false;
  mediaSession(get().queue[index] ?? null);
  window.setTimeout(preloadNext, 1500);
  saveQueue();
}

function onEnded(deck: Deck) {
  if (deck !== decks[active]) return;
  if (get().repeat === "one") {
    deck.el.currentTime = 0;
    void deck.el.play();
    counted = false;
    listened = 0;
    return;
  }
  if (!handoff) {
    const n = nextIndex(get().index);
    if (n === null) {
      set({ playing: false });
      return;
    }
    advance(0);
  }
}

function onError(deck: Deck) {
  if (deck !== decks[active] || !deck.track) return;
  set({ error: `“${deck.track.title}” could not be played.` });
  const n = nextIndex(get().index);
  if (n !== null && n !== get().index) window.setTimeout(() => skip(1), 800);
}

let saveTimer = 0;
function saveQueue() {
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    const { queue, index } = get();
    const ids = [...new Set(queue.map((t) => t.id))].slice(0, 250);
    const current = queue[index]?.id ?? null;
    void api(`${M}/queue`, { method: "PUT", body: { itemIds: ids, currentId: ids.includes(current ?? -1) ? current : null } }).catch(() => {});
  }, 600);
}

function stopRadio() {
  if (radio) {
    radio.pause();
    radio.removeAttribute("src");
    radio.load();
  }
  set({ station: null });
}

// ---------------------------------------------------------------------------
// Public controls
// ---------------------------------------------------------------------------

export function playTracks(tracks: Track[], start = 0, shuffle = false) {
  if (!tracks.length) return;
  ensureAudio();
  stopRadio();
  let queue = [...tracks];
  let index = start;
  let original: Track[] | null = null;
  if (shuffle) {
    original = queue;
    const first = queue[start]!;
    const rest = queue.filter((_, i) => i !== start).sort(() => Math.random() - 0.5);
    queue = [first, ...rest];
    index = 0;
  }
  set({ queue, index, original });
  for (const d of decks) d.el.pause();
  const deck = decks[active]!;
  load(deck, queue[index]!);
  deck.el.currentTime = 0;
  void deck.el.play().catch(playFailed);
  began(index);
  startTick();
}

export function enqueue(tracks: Track[], next = false) {
  const { queue, index } = get();
  if (!queue.length) {
    playTracks(tracks);
    return;
  }
  const q = [...queue];
  q.splice(next ? index + 1 : q.length, 0, ...tracks);
  set({ queue: q });
  preloadNext();
  saveQueue();
}

export function toggle() {
  const { station, queue } = get();
  if (station && radio) {
    if (radio.paused) void radio.play();
    else radio.pause();
    set({ playing: !radio.paused });
    return;
  }
  if (!queue.length) return;
  ensureAudio();
  const deck = decks[active]!;
  if (!deck.track) load(deck, queue[get().index]!);
  if (deck.el.paused) {
    void deck.el.play().then(() => set({ playing: true }), playFailed);
    startTick();
  } else {
    deck.el.pause();
    set({ playing: false });
  }
}

export function skip(delta: 1 | -1) {
  const { queue, index, position } = get();
  if (!queue.length) return;
  if (delta === -1 && position > 3) {
    seek(0);
    return;
  }
  let n = index + delta;
  if (n < 0) n = get().repeat === "all" ? queue.length - 1 : 0;
  if (n >= queue.length) {
    if (get().repeat !== "all") return;
    n = 0;
  }
  ensureAudio();
  for (const d of decks) d.el.pause();
  const deck = decks[active]!;
  load(deck, queue[n]!);
  deck.el.currentTime = 0;
  void deck.el.play().catch(() => {});
  began(n);
  startTick();
}

export function jump(i: number) {
  const { queue } = get();
  if (i < 0 || i >= queue.length) return;
  ensureAudio();
  for (const d of decks) d.el.pause();
  const deck = decks[active]!;
  load(deck, queue[i]!);
  void deck.el.play().catch(() => {});
  began(i);
  startTick();
}

export function seek(secs: number) {
  const deck = decks[active];
  if (deck) deck.el.currentTime = Math.max(0, secs);
  handoff = false;
}

export function setVolume(v: number) {
  localStorage.setItem("music-volume", String(v));
  set({ volume: v, muted: false });
  applyVolume();
}

export function toggleMute() {
  set({ muted: !get().muted });
  applyVolume();
}

export function cycleRepeat() {
  const next: Repeat = get().repeat === "off" ? "all" : get().repeat === "all" ? "one" : "off";
  localStorage.setItem("music-repeat", next);
  set({ repeat: next });
  preloadNext();
}

export function toggleShuffle() {
  const { queue, index, original } = get();
  const current = queue[index];
  if (!current) return;
  if (original) {
    set({ queue: original, index: Math.max(0, original.findIndex((t) => t.id === current.id)), original: null });
  } else {
    const rest = queue.filter((_, i) => i !== index).sort(() => Math.random() - 0.5);
    set({ original: queue, queue: [current, ...rest], index: 0 });
  }
  preloadNext();
  saveQueue();
}

export function removeAt(i: number) {
  const { queue, index } = get();
  if (i === index) return;
  const q = queue.filter((_, j) => j !== i);
  set({ queue: q, index: i < index ? index - 1 : index });
  preloadNext();
  saveQueue();
}

export function move(from: number, to: number) {
  const { queue, index } = get();
  if (to < 0 || to >= queue.length) return;
  const q = [...queue];
  const [t] = q.splice(from, 1);
  q.splice(to, 0, t!);
  const cur = queue[index]!;
  set({ queue: q, index: q.findIndex((x) => x.id === cur.id) });
  preloadNext();
  saveQueue();
}

export function playStation(s: Station) {
  for (const d of decks) d.el.pause();
  if (!radio) {
    radio = new Audio();
    radio.addEventListener("error", () => set({ error: `${get().station?.name ?? "The station"} could not be played. Stations on plain http do not play when Feather is opened over https.`, playing: false }));
  }
  radio.src = s.streamUrl;
  applyVolume();
  void radio.play().then(() => set({ playing: true }), () => {});
  set({ station: s, error: null });
  if ("mediaSession" in navigator) navigator.mediaSession.metadata = new MediaMetadata({ title: s.name, artist: "Internet radio" });
}

export function setPrefs(p: Prefs) {
  set({ prefs: p });
  for (const d of decks) if (d.gain && ctx && d.track) d.gain.gain.setValueAtTime(gainFor(d.track), ctx.currentTime);
}

/** Restores the saved queue (paused) and preferences after sign-in. */
let restored = false;
export async function restore() {
  if (restored) return;
  restored = true;
  try {
    const [prefs, q] = await Promise.all([
      api<Prefs>(`${M}/prefs`),
      api<{ items: { id: number }[]; currentId: number | null }>(`/v1/media/music/queue`),
    ]);
    set({ prefs });
    if (q.items.length && !get().queue.length) {
      const all = await api<Track[]>(`${M}/tracks?limit=5000`);
      const byId = new Map(all.map((t) => [t.id, t]));
      const queue = q.items.map((i) => byId.get(i.id)).filter((t): t is Track => Boolean(t));
      set({ queue, index: Math.max(0, queue.findIndex((t) => t.id === q.currentId)) });
    }
  } catch {
    /* music not set up yet */
  }
  if ("mediaSession" in navigator) {
    navigator.mediaSession.setActionHandler("play", () => toggle());
    navigator.mediaSession.setActionHandler("pause", () => toggle());
    navigator.mediaSession.setActionHandler("nexttrack", () => skip(1));
    navigator.mediaSession.setActionHandler("previoustrack", () => skip(-1));
    navigator.mediaSession.setActionHandler("seekto", (d) => d.seekTime !== undefined && seek(d.seekTime));
  }
}

export function currentTrack() {
  const { queue, index } = get();
  return queue[index] ?? null;
}

export function updateTrack(t: Track) {
  set({ queue: get().queue.map((x) => (x.id === t.id ? { ...x, ...t } : x)) });
}

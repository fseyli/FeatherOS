import type Hls from "hls.js";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "../../components/icons";
import { api, errorMessage } from "../../lib/api";
import { clock, episodeLabel, poster, V, type Details } from "./api";

interface Cue { start: number; end: number; text: string }

function parseVtt(vtt: string): Cue[] {
  const toSecs = (t: string) => {
    const parts = t.trim().split(":").map(Number);
    return parts.length === 3 ? parts[0]! * 3600 + parts[1]! * 60 + parts[2]! : parts[0]! * 60 + (parts[1] ?? 0);
  };
  const cues: Cue[] = [];
  for (const block of vtt.replace(/\r/g, "").split(/\n\n+/)) {
    const lines = block.split("\n");
    const i = lines.findIndex((l) => l.includes("-->"));
    if (i < 0) continue;
    const [a, b] = lines[i]!.split("-->");
    cues.push({ start: toSecs(a!), end: toSecs(b!.trim().split(" ")[0]!), text: lines.slice(i + 1).join("\n").replace(/<[^>]+>/g, "") });
  }
  return cues;
}

type Menu = null | "audio" | "subs" | "quality" | "speed";

function Btn({ icon, label, onClick, active = false }: { icon: IconName; label: string; onClick: () => void; active?: boolean }) {
  return (
    <button type="button" onClick={onClick} aria-label={label} title={label} aria-pressed={active || undefined}
      className={`grid size-10 place-items-center rounded-full transition-colors ${active ? "bg-white text-black" : "text-white hover:bg-white/15"}`}>
      <Icon name={icon} size={20} />
    </button>
  );
}

export function Player({ id, room, onClose, onNext }: { id: number; room?: string | null; onClose: () => void; onNext: (id: number) => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const hls = useRef<Hls | null>(null);
  const session = useRef<string | null>(null);
  const socket = useRef<WebSocket | null>(null);
  const remote = useRef(false);
  const [d, setD] = useState<Details | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [audio, setAudio] = useState(0);
  const [sub, setSub] = useState<string | null>(null);
  const [height, setHeight] = useState(0);
  const [base, setBase] = useState(0);
  const [start, setStart] = useState<number | null>(null);
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [buffering, setBuffering] = useState(true);
  const [cues, setCues] = useState<Cue[]>([]);
  const [menu, setMenu] = useState<Menu>(null);
  const [rate, setRate] = useState(1);
  const [show, setShow] = useState(true);
  const [hover, setHover] = useState<{ x: number; t: number } | null>(null);
  const [countdown, setCountdown] = useState<number | null>(null);
  const [resumeChip, setResumeChip] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const hideTimer = useRef(0);

  useEffect(() => {
    setD(null);
    setError(null);
    setCountdown(null);
    void api<Details>(`${V}/details/${id}`).then((x) => {
      setD(x);
      const resume = !x.item.completed && x.item.position > 30 ? x.item.position : 0;
      setStart(resume);
      setResumeChip(resume > 0);
      const def = x.subtitles.find((s) => s.default && !s.bitmap);
      setSub(def?.key ?? null);
      setAudio(Math.max(0, x.audioTracks.findIndex((t) => t.default)));
    }, (e: unknown) => setError(errorMessage(e)));
  }, [id]);

  const burn = d?.subtitles.find((s) => s.key === sub && s.bitmap)?.index ?? null;
  // Direct and remux play the first audio track only; other choices need HLS.
  const mode = !d ? null : audio > 0 || burn !== null || height > 0 ? "transcode" : d.playback;
  const duration = d?.item.duration ?? 0;

  // Load the source when what we need changes.
  useEffect(() => {
    const el = video.current;
    if (!d || !el || start === null || !mode) return;
    let cancelled = false;
    setBuffering(true);
    const cleanup = () => {
      hls.current?.destroy();
      hls.current = null;
      if (session.current) {
        void fetch(`/api${V}/hls/${session.current}/stop`, { method: "DELETE", credentials: "same-origin" });
        session.current = null;
      }
    };
    cleanup();
    if (mode === "direct") {
      setBase(0);
      el.src = `/api/v1/media/movies/items/${id}/file`;
      el.currentTime = start;
      void el.play().catch(() => {});
    } else if (mode === "remux") {
      setBase(start);
      el.src = `/api/v1/media/movies/items/${id}/stream?start=${start.toFixed(1)}`;
      void el.play().catch(() => {});
    } else {
      setBase(0);
      void api<{ session: string; playlist: string; encoder: string }>(`${V}/details/${id}/hls`, { method: "POST", body: { audio, height, burn } }).then(async (r) => {
        if (cancelled) return;
        session.current = r.session;
        const { default: HlsLib } = await import("hls.js");
        if (HlsLib.isSupported()) {
          const h = new HlsLib({ startPosition: start, maxBufferLength: 30 });
          hls.current = h;
          h.on(HlsLib.Events.ERROR, (_e, data) => data.fatal && setError("The stream stopped. The server may be busy converting other videos."));
          h.loadSource(r.playlist);
          h.attachMedia(el);
        } else {
          el.src = r.playlist;
          el.currentTime = start;
        }
        void el.play().catch(() => {});
      }, (e: unknown) => setError(errorMessage(e)));
    }
    return () => {
      cancelled = true;
      cleanup();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [d, mode, audio, burn, height, start, id]);

  // Text subtitles are drawn by the player so they stay in sync in every mode.
  useEffect(() => {
    setCues([]);
    const s = d?.subtitles.find((x) => x.key === sub);
    if (!s || s.bitmap) return;
    void fetch(`/api${V}/details/${id}/subtitles/${s.key}.vtt`, { credentials: "same-origin" }).then((r) => (r.ok ? r.text() : Promise.reject(new Error(r.statusText)))).then((t) => setCues(parseVtt(t)), () => setNote("Those subtitles could not be loaded."));
  }, [sub, d, id]);

  const position = useCallback(() => base + (video.current?.currentTime ?? 0), [base]);

  useEffect(() => {
    if (!note) return;
    const t = window.setTimeout(() => setNote(null), 3500);
    return () => window.clearTimeout(t);
  }, [note]);

  const save = useCallback(() => {
    if (!d) return;
    void api(`${V}/details/${id}/progress`, { method: "PUT", body: { position: position() } }).catch(() => {});
  }, [d, id, position]);

  useEffect(() => {
    const t = window.setInterval(() => playing && save(), 10000);
    return () => window.clearInterval(t);
  }, [playing, save]);

  const seek = useCallback((t: number) => {
    const el = video.current;
    if (!el) return;
    const target = Math.max(0, Math.min(duration || t, t));
    if (mode === "remux") setStart(target);
    else el.currentTime = target;
    if (socket.current && !remote.current) socket.current.send(JSON.stringify({ type: "seek", position: target }));
  }, [duration, mode]);

  const toggle = useCallback(() => {
    const el = video.current;
    if (!el) return;
    if (el.paused) void el.play();
    else el.pause();
  }, []);

  const close = useCallback(() => {
    save();
    if (document.fullscreenElement) void document.exitFullscreen();
    onClose();
  }, [save, onClose]);

  // Watch together.
  useEffect(() => {
    if (!room) return;
    const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api${V}/together/${room}`);
    socket.current = ws;
    ws.onmessage = (ev) => {
      const m = JSON.parse(ev.data as string) as { type: string; from: string; position?: number };
      const el = video.current;
      if (m.type === "joined" || m.type === "left") {
        setNote(`${m.from} ${m.type === "joined" ? "joined" : "left"}`);
        if (m.type === "joined" && el) ws.send(JSON.stringify({ type: el.paused ? "pause" : "play", position: position() }));
        return;
      }
      if (!el) return;
      remote.current = true;
      if (typeof m.position === "number" && Math.abs(position() - m.position) > 1.5) seek(m.position);
      if (m.type === "play") void el.play().catch(() => {});
      if (m.type === "pause") el.pause();
      window.setTimeout(() => (remote.current = false), 300);
    };
    ws.onerror = () => setNote("Watch together lost its connection.");
    return () => ws.close();
  }, [room, position, seek]);

  const share = (type: "play" | "pause") => {
    if (socket.current?.readyState === WebSocket.OPEN && !remote.current) socket.current.send(JSON.stringify({ type, position: position() }));
  };

  // Up next: at the credits or 25 seconds from the end.
  useEffect(() => {
    if (!d?.next || countdown !== null) return;
    const near = (d.creditsStart !== null && time >= d.creditsStart) || (duration > 60 && duration - time < 25);
    if (near && playing) setCountdown(10);
  }, [time, d, duration, playing, countdown]);
  useEffect(() => {
    if (countdown === null || !d?.next) return;
    if (countdown <= 0) {
      save();
      onNext(d.next.id);
      return;
    }
    const t = window.setTimeout(() => setCountdown((c) => (c === null ? null : c - 1)), 1000);
    return () => window.clearTimeout(t);
  }, [countdown, d, onNext, save]);

  useEffect(() => {
    if (!resumeChip) return;
    const t = window.setTimeout(() => setResumeChip(false), 7000);
    return () => window.clearTimeout(t);
  }, [resumeChip]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !document.fullscreenElement) close();
      else if (e.key === " " || e.key === "k") {
        e.preventDefault();
        toggle();
      } else if (e.key === "ArrowRight") seek(position() + 10);
      else if (e.key === "ArrowLeft") seek(position() - 10);
      else if (e.key === "f") void (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen());
      else if (e.key === "m" && video.current) video.current.muted = !video.current.muted;
      wake();
    };
    document.addEventListener("keydown", onKey);
    const { overflow } = document.body.style;
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = overflow;
    };
  });

  const wake = () => {
    setShow(true);
    window.clearTimeout(hideTimer.current);
    hideTimer.current = window.setTimeout(() => !menu && setShow(false), 3000);
  };

  const cue = cues.find((c) => time >= c.start && time <= c.end);
  const inIntro = d?.intro && time >= d.intro.start && time < d.intro.end - 1;
  const tp = d?.trickplay;
  const aspect = d?.video.width && d.video.height ? d.video.height / d.video.width : 9 / 16;
  const thumbAt = (t: number) => {
    if (!tp) return null;
    const idx = Math.min(Math.floor(t / tp.interval), tp.sprites * 100 - 1);
    const sheet = Math.floor(idx / 100) + 1;
    const cell = idx % 100;
    const h = Math.round(tp.width * aspect);
    return { url: `/api${V}/details/${id}/trickplay/${String(sheet).padStart(3, "0")}.jpg`, x: -(cell % tp.columns) * tp.width, y: -Math.floor(cell / tp.columns) * h, h };
  };
  const preview = hover ? thumbAt(hover.t) : null;
  const title = d ? (d.item.kind === "episode" ? `${d.item.showTitle ?? ""} · ${episodeLabel(d.item)} · ${d.item.title}` : d.item.title) : "";

  return createPortal(
    <div role="dialog" aria-modal="true" aria-label={title || "Player"} className={`fixed inset-0 z-[70] bg-black text-white ${show ? "" : "cursor-none"}`} onMouseMove={wake} onClick={() => setMenu(null)}>
      <video ref={video} className="size-full" playsInline poster={d ? poster(d.item, "preview") ?? undefined : undefined}
        onTimeUpdate={() => setTime(position())} onPlay={() => { setPlaying(true); share("play"); }} onPause={() => { setPlaying(false); share("pause"); save(); }}
        onWaiting={() => setBuffering(true)} onPlaying={() => setBuffering(false)} onCanPlay={() => setBuffering(false)}
        onEnded={() => { save(); if (d?.next) onNext(d.next.id); }}
        onError={() => mode !== "transcode" && d && setError(null)}
        onClick={(e) => { e.stopPropagation(); toggle(); }} />
      {cue && <p className="pointer-events-none absolute inset-x-0 bottom-24 mx-auto w-fit max-w-[80%] rounded-lg bg-black/70 px-4 py-1.5 text-center text-[clamp(16px,2.4vw,30px)] leading-snug whitespace-pre-line shadow">{cue.text}</p>}
      {buffering && !error && <span className="pointer-events-none absolute top-1/2 left-1/2 size-12 -translate-1/2 animate-spin rounded-full border-4 border-white/25 border-t-white" aria-label="Loading" />}
      {error && <div role="alert" className="absolute top-1/2 left-1/2 max-w-md -translate-1/2 rounded-2xl bg-black/80 p-5 text-center"><p>{error}</p><button type="button" className="btn btn-on-dark mt-3" onClick={close}>Close</button></div>}
      {note && <p className="absolute top-20 left-1/2 -translate-x-1/2 rounded-full bg-white/15 px-4 py-1.5 text-sm backdrop-blur">{note}</p>}

      <div className={`absolute inset-0 transition-opacity duration-300 ${show || !playing ? "opacity-100" : "pointer-events-none opacity-0"}`}>
        <div className="absolute inset-x-0 top-0 flex items-center gap-2 bg-gradient-to-b from-black/80 to-transparent p-4">
          <Btn icon="arrowLeft" label="Close (Esc)" onClick={close} />
          <p className="min-w-0 flex-1 truncate font-display text-lg font-bold">{title}</p>
          {room && <span className="rounded-full bg-white/15 px-3 py-1 text-xs font-semibold">Watching together · {room}</span>}
        </div>

        {resumeChip && start !== null && start > 0 && (
          <button type="button" onClick={(e) => { e.stopPropagation(); setResumeChip(false); setStart(0); if (mode !== "remux" && video.current) video.current.currentTime = 0; }}
            className="absolute bottom-28 left-6 rounded-full bg-white/15 px-4 py-2 text-sm font-semibold backdrop-blur hover:bg-white/25">Resumed at {clock(start)} · Start over</button>
        )}
        {inIntro && <button type="button" onClick={(e) => { e.stopPropagation(); seek(d!.intro!.end); }} className="absolute right-6 bottom-28 rounded-full bg-white px-5 py-2.5 text-sm font-bold text-black shadow-lg">Skip intro</button>}
        {countdown !== null && d?.next && (
          <div className="absolute right-6 bottom-28 flex w-80 gap-3 rounded-2xl bg-black/80 p-3 backdrop-blur" onClick={(e) => e.stopPropagation()}>
            <span className="h-16 w-28 flex-none overflow-hidden rounded-lg bg-white/10">{poster(d.next) && <img src={poster(d.next)!} alt="" className="size-full object-cover" />}</span>
            <div className="min-w-0 flex-1">
              <p className="text-xs text-white/60">Next episode in {countdown}</p>
              <p className="truncate text-sm font-semibold">{d.next.title}</p>
              <div className="mt-1.5 flex gap-2">
                <button type="button" className="rounded-full bg-white px-3 py-1 text-xs font-bold text-black" onClick={() => { save(); onNext(d.next!.id); }}>Play now</button>
                <button type="button" className="rounded-full bg-white/15 px-3 py-1 text-xs" onClick={() => setCountdown(null)}>Cancel</button>
              </div>
            </div>
          </div>
        )}

        <div className="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/85 to-transparent px-4 pt-10 pb-4 sm:px-6" onClick={(e) => e.stopPropagation()}>
          <div className="relative" onMouseLeave={() => setHover(null)}
            onMouseMove={(e) => { const r = e.currentTarget.getBoundingClientRect(); const x = e.clientX - r.left; setHover({ x, t: (x / r.width) * duration }); }}>
            {hover && (
              <div className="pointer-events-none absolute bottom-6 -translate-x-1/2" style={{ left: Math.min(Math.max(hover.x, 130), (video.current?.clientWidth ?? 1000) - 130) }}>
                {preview && <div className="overflow-hidden rounded-lg ring-2 ring-white" style={{ width: tp!.width, height: preview.h, backgroundImage: `url(${preview.url})`, backgroundPosition: `${preview.x}px ${preview.y}px` }} />}
                <p className="mt-1 text-center font-mono text-xs">{clock(hover.t)}</p>
              </div>
            )}
            <input type="range" min={0} max={duration || 1} step={1} value={Math.min(time, duration || 1)} onChange={(e) => seek(Number(e.target.value))} aria-label="Position" className="h-1.5 w-full accent-white" />
            {d?.chapters.map((c) => duration > 0 && <span key={c.start} className="pointer-events-none absolute top-1/2 h-2 w-0.5 -translate-y-1/2 bg-black/60" style={{ left: `${(c.start / duration) * 100}%` }} />)}
          </div>
          <div className="mt-2 flex items-center gap-1">
            <Btn icon={playing ? "pause" : "play"} label={playing ? "Pause (Space)" : "Play (Space)"} onClick={toggle} />
            <Btn icon="undo" label="Back 10 seconds (←)" onClick={() => seek(position() - 10)} />
            <Btn icon="rotate" label="Forward 10 seconds (→)" onClick={() => seek(position() + 10)} />
            <span className="ml-2 font-mono text-sm text-white/80">{clock(time)} / {clock(duration)}</span>
            <span className="flex-1" />
            <div className="relative">
              <Btn icon="list" label="Audio" onClick={() => setMenu(menu === "audio" ? null : "audio")} active={menu === "audio"} />
              {menu === "audio" && d && (
                <div className="absolute right-0 bottom-12 w-60 rounded-2xl bg-[#1b1b1b] p-1.5 text-sm shadow-xl ring-1 ring-white/10">
                  {d.audioTracks.length === 0 && <p className="px-3 py-2 text-white/60">One audio track</p>}
                  {d.audioTracks.map((t, i) => (
                    <button key={t.index} type="button" onClick={() => { setStart(position()); setAudio(i); setMenu(null); }} className={`flex w-full items-center gap-2 rounded-xl px-3 py-2 text-left hover:bg-white/10 ${i === audio ? "font-semibold" : "text-white/75"}`}>
                      {i === audio && <Icon name="check" size={14} />}{t.title ?? t.language ?? `Track ${i + 1}`} <span className="ml-auto text-xs text-white/45">{t.codec?.toUpperCase()}{t.channels ? ` ${t.channels}ch` : ""}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
            <div className="relative">
              <Btn icon="chat" label="Subtitles" onClick={() => setMenu(menu === "subs" ? null : "subs")} active={menu === "subs" || sub !== null} />
              {menu === "subs" && d && (
                <div className="absolute right-0 bottom-12 w-64 rounded-2xl bg-[#1b1b1b] p-1.5 text-sm shadow-xl ring-1 ring-white/10">
                  <button type="button" onClick={() => { setSub(null); setMenu(null); }} className={`flex w-full rounded-xl px-3 py-2 text-left hover:bg-white/10 ${sub === null ? "font-semibold" : "text-white/75"}`}>Off</button>
                  {d.subtitles.map((s) => (
                    <button key={s.key} type="button" onClick={() => { if (s.bitmap) setStart(position()); setSub(s.key); setMenu(null); }} className={`flex w-full items-center gap-2 rounded-xl px-3 py-2 text-left hover:bg-white/10 ${s.key === sub ? "font-semibold" : "text-white/75"}`}>
                      {s.label}<span className="ml-auto text-xs text-white/45">{s.embedded ? (s.bitmap ? "picture" : "in file") : "file"}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
            <div className="relative">
              <Btn icon="sliders" label="Quality" onClick={() => setMenu(menu === "quality" ? null : "quality")} active={menu === "quality"} />
              {menu === "quality" && (
                <div className="absolute right-0 bottom-12 w-56 rounded-2xl bg-[#1b1b1b] p-1.5 text-sm shadow-xl ring-1 ring-white/10">
                  {[[0, mode === "transcode" ? "Best" : "Original"], [1080, "1080p"], [720, "720p (less data)"], [480, "480p (slow connections)"]].map(([h, l]) => (
                    <button key={h} type="button" onClick={() => { setStart(position()); setHeight(h as number); setMenu(null); }} className={`flex w-full rounded-xl px-3 py-2 text-left hover:bg-white/10 ${height === h ? "font-semibold" : "text-white/75"}`}>{l}</button>
                  ))}
                  <p className="px-3 pt-1 pb-2 text-xs text-white/45">{mode === "direct" ? "Playing the original file" : mode === "remux" ? "Original picture, converted sound" : "Converted on the server"}</p>
                </div>
              )}
            </div>
            <div className="relative">
              <button type="button" onClick={() => setMenu(menu === "speed" ? null : "speed")} className="h-10 rounded-full px-3 font-mono text-sm hover:bg-white/15" aria-label="Playback speed">{rate}×</button>
              {menu === "speed" && (
                <div className="absolute right-0 bottom-12 rounded-2xl bg-[#1b1b1b] p-1.5 text-sm shadow-xl ring-1 ring-white/10">
                  {[0.5, 0.75, 1, 1.25, 1.5, 2].map((r) => <button key={r} type="button" onClick={() => { setRate(r); if (video.current) video.current.playbackRate = r; setMenu(null); }} className={`block w-full rounded-xl px-4 py-1.5 text-left hover:bg-white/10 ${rate === r ? "font-semibold" : "text-white/75"}`}>{r}×</button>)}
                </div>
              )}
            </div>
            {"pictureInPictureEnabled" in document && <Btn icon="columns" label="Picture in picture" onClick={() => void video.current?.requestPictureInPicture().catch(() => {})} />}
            <Btn icon="maximize" label="Full screen (F)" onClick={() => void (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen())} />
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}

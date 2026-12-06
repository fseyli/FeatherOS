import { AnimatePresence, motion } from "framer-motion";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "../../components/icons";
import { errorMessage } from "../../lib/api";
import { bulk, G, originalSrc, thumbSrc, wallDate, type GItem } from "./api";
import { InfoPanel } from "./InfoPanel";

const BROWSER_IMAGE = /\.(jpe?g|png|webp|gif|avif|bmp)$/i;

function ToolButton({ icon, label, onClick, active = false, disabled = false }: { icon: IconName; label: string; onClick: () => void; active?: boolean; disabled?: boolean }) {
  return (
    <button type="button" onClick={onClick} disabled={disabled} title={label} aria-label={label} aria-pressed={active || undefined}
      className={`grid size-10 place-items-center rounded-full transition-colors disabled:opacity-40 ${active ? "bg-white text-black" : "text-white hover:bg-white/12"}`}>
      <Icon name={icon} size={19} />
    </button>
  );
}

/** Zoom and pan for one photo: wheel, pinch, double-click/tap and drag. */
function ZoomImage({ item, onZoomChange, onSwipe }: { item: GItem; onZoomChange: (zoomed: boolean) => void; onSwipe: (dir: "left" | "right" | "down") => void }) {
  const [scale, setScale] = useState(1);
  const [pos, setPos] = useState({ x: 0, y: 0 });
  const [full, setFull] = useState(false);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const start = useRef<{ x: number; y: number; pos: { x: number; y: number }; dist: number; scale: number; t: number } | null>(null);
  const preview = thumbSrc(item, "preview");
  const canFull = BROWSER_IMAGE.test(item.name) && !item.edited;

  useEffect(() => {
    onZoomChange(scale > 1.01);
    if (scale > 1.6 && canFull) setFull(true);
  }, [scale, canFull, onZoomChange]);

  const zoomTo = (next: number, cx = 0, cy = 0) => {
    const s = Math.min(8, Math.max(1, next));
    setPos((p) => (s === 1 ? { x: 0, y: 0 } : { x: cx - ((cx - p.x) * s) / scale, y: cy - ((cy - p.y) * s) / scale }));
    setScale(s);
  };

  const center = (e: { clientX: number; clientY: number }, el: HTMLElement) => {
    const r = el.getBoundingClientRect();
    return { x: e.clientX - r.left - r.width / 2, y: e.clientY - r.top - r.height / 2 };
  };

  return (
    <div
      className="absolute inset-0 touch-none overflow-hidden"
      onWheel={(e) => {
        const c = center(e, e.currentTarget);
        zoomTo(scale * (e.deltaY < 0 ? 1.18 : 1 / 1.18), c.x, c.y);
      }}
      onDoubleClick={(e) => {
        const c = center(e, e.currentTarget);
        zoomTo(scale > 1 ? 1 : 2.5, c.x, c.y);
      }}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pts = [...pointers.current.values()];
        const dist = pts.length === 2 ? Math.hypot(pts[0]!.x - pts[1]!.x, pts[0]!.y - pts[1]!.y) : 0;
        start.current = { x: e.clientX, y: e.clientY, pos, dist, scale, t: Date.now() };
      }}
      onPointerMove={(e) => {
        if (!pointers.current.has(e.pointerId) || !start.current) return;
        pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const pts = [...pointers.current.values()];
        if (pts.length === 2 && start.current.dist) {
          const d = Math.hypot(pts[0]!.x - pts[1]!.x, pts[0]!.y - pts[1]!.y);
          setScale(Math.min(8, Math.max(1, (start.current.scale * d) / start.current.dist)));
        } else if (scale > 1) {
          setPos({ x: start.current.pos.x + e.clientX - start.current.x, y: start.current.pos.y + e.clientY - start.current.y });
        }
      }}
      onPointerUp={(e) => {
        pointers.current.delete(e.pointerId);
        const s = start.current;
        if (s && pointers.current.size === 0 && scale <= 1.01) {
          const dx = e.clientX - s.x;
          const dy = e.clientY - s.y;
          const quick = Date.now() - s.t < 600;
          if (quick && Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy)) onSwipe(dx < 0 ? "left" : "right");
          else if (quick && dy > 90 && dy > Math.abs(dx)) onSwipe("down");
        }
        if (scale <= 1.01) setPos({ x: 0, y: 0 });
      }}
    >
      <div className="absolute inset-0 flex items-center justify-center p-2 pt-16 sm:p-6 sm:pt-16" style={{ transform: `translate(${pos.x}px, ${pos.y}px) scale(${scale})`, transition: pointers.current.size ? "none" : "transform 160ms ease-out" }}>
        {preview ? (
          <img src={full ? originalSrc(item.id) : preview} alt={item.name} draggable={false} className="max-h-full max-w-full object-contain select-none" />
        ) : (
          <div className="grid place-items-center gap-3 text-white/70"><Icon name="image" size={48} /><p className="text-sm">{item.state === 0 ? "Preparing a preview…" : "No preview for this file. Download the original to open it."}</p></div>
        )}
      </div>
    </div>
  );
}

function VideoPlayer({ item }: { item: GItem }) {
  const [compat, setCompat] = useState(false);
  const src = compat ? `/api${G}/items/${item.id}/stream` : originalSrc(item.id);
  return (
    <div className="absolute inset-0 grid place-items-center p-4">
      <video key={src} src={src} controls autoPlay playsInline poster={thumbSrc(item, "preview") ?? undefined}
        onError={() => !compat && setCompat(true)} className="size-full rounded-lg bg-black object-contain" />
    </div>
  );
}

export function Viewer({
  items, index, onIndex, onClose, onChanged, onRemoved, onEdit, onShare, onAddToAlbum, extraActions,
}: {
  items: GItem[];
  index: number;
  onIndex: (i: number) => void;
  onClose: () => void;
  onChanged: (item: GItem) => void;
  onRemoved: (ids: number[]) => void;
  onEdit?: (item: GItem) => void;
  onShare: (ids: number[]) => void;
  onAddToAlbum: (ids: number[]) => void;
  extraActions?: (item: GItem) => ReactNode;
}) {
  const item = items[index]!;
  const [infoOpen, setInfoOpen] = useState(() => window.innerWidth >= 1280 && localStorage.getItem("gallery-info") === "1");
  const [zoomed, setZoomed] = useState(false);
  const [slideshow, setSlideshow] = useState<number | null>(null);
  const [live, setLive] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [menu, setMenu] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  const go = useCallback((delta: number) => {
    const next = index + delta;
    if (next >= 0 && next < items.length) {
      onIndex(next);
      setLive(false);
    } else if (slideshow) {
      setSlideshow(null);
    }
  }, [index, items.length, onIndex, slideshow]);

  const act = useCallback(async (fn: () => Promise<void>) => {
    setMessage(null);
    try {
      await fn();
    } catch (e) {
      setMessage(errorMessage(e));
    }
  }, []);

  const favorite = useCallback(() => act(async () => {
    await bulk([item.id], "favorite", !item.favorite);
    onChanged({ ...item, favorite: !item.favorite });
  }), [act, item, onChanged]);

  const remove = useCallback((action: "trash" | "archive" | "hide") => act(async () => {
    await bulk([item.id], action, action === "trash" ? undefined : true);
    onRemoved([item.id]);
    if (items.length <= 1) onClose();
    else if (index >= items.length - 1) onIndex(index - 1);
  }), [act, item, items.length, index, onClose, onIndex, onRemoved]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement)?.closest("input, textarea, select")) return;
      if (e.key === "Escape") onClose();
      else if (e.key === "ArrowRight") go(1);
      else if (e.key === "ArrowLeft") go(-1);
      else if (e.key === "i") setInfoOpen((v) => !v);
      else if (e.key === "f") void favorite();
      else if (e.key === "Delete") void remove("trash");
      else if (e.key === " " && slideshow !== null) {
        e.preventDefault();
        setSlideshow(null);
      }
    };
    document.addEventListener("keydown", onKey);
    const { overflow } = document.body.style;
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = overflow;
    };
  }, [go, onClose, favorite, remove, slideshow]);

  useEffect(() => localStorage.setItem("gallery-info", infoOpen ? "1" : "0"), [infoOpen]);

  // Slideshow: advance on a timer; videos play through first.
  useEffect(() => {
    if (slideshow === null || item?.mediaType === "video") return;
    const t = window.setTimeout(() => go(1), slideshow * 1000);
    return () => window.clearTimeout(t);
  }, [slideshow, index, go, item?.mediaType]);

  // Preload neighbours' previews.
  useEffect(() => {
    for (const d of [1, -1, 2]) {
      const n = items[index + d];
      const src = n && thumbSrc(n, "preview");
      if (src) new Image().src = src;
    }
  }, [index, items]);

  if (!item) return null;
  const liveSrc = item.motion ? `/api${G}/items/${item.id}/motion` : item.liveVideoId ? originalSrc(item.liveVideoId) : null;

  return createPortal(
    <motion.div ref={root} role="dialog" aria-modal="true" aria-label={item.name} className="fixed inset-0 z-[60] flex bg-black text-white"
      initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.18 }}>
      <div className="relative min-w-0 flex-1">
        <div className="absolute inset-x-0 top-0 z-10 flex items-center gap-1 bg-gradient-to-b from-black/70 to-transparent px-2 pt-2 pb-8 sm:px-4">
          <ToolButton icon="arrowLeft" label="Close (Esc)" onClick={onClose} />
          <div className="ml-1 min-w-0 flex-1">
            <p className="truncate text-sm font-semibold">{wallDate(item.takenAt, { dateStyle: "long", timeStyle: "short" })}</p>
            <p className="truncate text-xs text-white/65">{item.place ?? item.name} · {index + 1} of {items.length}</p>
          </div>
          {liveSrc && <ToolButton icon="play" label={live ? "Stop the live clip" : "Play the live clip"} active={live} onClick={() => setLive((v) => !v)} />}
          <ToolButton icon="heart" label={item.favorite ? "Remove from favourites (F)" : "Add to favourites (F)"} active={item.favorite} onClick={() => void favorite()} />
          <ToolButton icon="info" label="Details (I)" active={infoOpen} onClick={() => setInfoOpen((v) => !v)} />
          {onEdit && item.mediaType === "image" && <ToolButton icon="sliders" label="Edit" onClick={() => onEdit(item)} />}
          <ToolButton icon="share" label="Share a link" onClick={() => onShare([item.id])} />
          <span className="hidden sm:contents">
            <ToolButton icon="download" label="Download original" onClick={() => { location.href = originalSrc(item.id, true); }} />
            <ToolButton icon={slideshow === null ? "play" : "pause"} label={slideshow === null ? "Slideshow" : "Pause slideshow (Space)"} active={slideshow !== null}
              onClick={() => setSlideshow((s) => (s === null ? Number(localStorage.getItem("gallery-slideshow") ?? 5) : null))} />
          </span>
          <div className="relative">
            <ToolButton icon="moreVertical" label="More actions" active={menu} onClick={() => setMenu((v) => !v)} />
            {menu && (
              <div className="absolute top-12 right-0 w-56 overflow-hidden rounded-2xl bg-[#1c1c1c] py-1.5 text-[13.5px] shadow-2xl ring-1 ring-white/10" onClick={() => setMenu(false)}>
                {[
                  { icon: "album" as const, label: "Add to album", run: () => onAddToAlbum([item.id]) },
                  { icon: "download" as const, label: "Download original", run: () => { location.href = originalSrc(item.id, true); } },
                  { icon: "archive" as const, label: "Archive", run: () => void remove("archive") },
                  { icon: "eyeoff" as const, label: "Hide", run: () => void remove("hide") },
                  { icon: "trash" as const, label: "Move to recycle bin (Del)", run: () => void remove("trash") },
                ].map((a) => (
                  <button key={a.label} type="button" onClick={a.run} className="flex w-full items-center gap-3 px-4 py-2.5 text-left hover:bg-white/8">
                    <Icon name={a.icon} size={17} /> {a.label}
                  </button>
                ))}
                {extraActions?.(item)}
                <div className="mt-1 border-t border-white/10 px-4 pt-2 pb-1.5 text-xs text-white/55">
                  Slideshow speed
                  <div className="mt-1.5 flex gap-1">
                    {[3, 5, 10].map((s) => (
                      <button key={s} type="button" onClick={(e) => { e.stopPropagation(); localStorage.setItem("gallery-slideshow", String(s)); if (slideshow !== null) setSlideshow(s); }}
                        className="rounded-full bg-white/10 px-2.5 py-1 text-white hover:bg-white/20">{s}s</button>
                    ))}
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>

        <AnimatePresence mode="popLayout" initial={false}>
          <motion.div key={item.id} className="absolute inset-0" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.16 }}>
            {item.mediaType === "video" ? (
              <VideoPlayer item={item} />
            ) : live && liveSrc ? (
              <div className="absolute inset-0 p-4"><video src={liveSrc} autoPlay playsInline onEnded={() => setLive(false)} className="size-full object-contain" /></div>
            ) : (
              <ZoomImage item={item} onZoomChange={setZoomed} onSwipe={(d) => (d === "down" ? onClose() : go(d === "left" ? 1 : -1))} />
            )}
          </motion.div>
        </AnimatePresence>

        {!zoomed && index > 0 && (
          <button type="button" aria-label="Previous (←)" onClick={() => go(-1)} className="absolute top-1/2 left-2 z-10 hidden size-12 -translate-y-1/2 place-items-center rounded-full bg-black/40 text-white hover:bg-black/70 sm:grid"><Icon name="chevronLeft" size={24} /></button>
        )}
        {!zoomed && index < items.length - 1 && (
          <button type="button" aria-label="Next (→)" onClick={() => go(1)} className="absolute top-1/2 right-2 z-10 hidden size-12 -translate-y-1/2 place-items-center rounded-full bg-black/40 text-white hover:bg-black/70 sm:grid"><Icon name="chevronRight" size={24} /></button>
        )}
        {message && <p role="alert" className="absolute bottom-6 left-1/2 z-10 -translate-x-1/2 rounded-full bg-rose px-4 py-2 text-sm text-white">{message}</p>}
      </div>
      <AnimatePresence>
        {infoOpen && (
          <motion.aside className="absolute inset-y-0 right-0 z-20 w-full max-w-[380px] overflow-y-auto bg-[#111] ring-1 ring-white/10 xl:static xl:z-auto"
            initial={{ x: 40, opacity: 0 }} animate={{ x: 0, opacity: 1 }} exit={{ x: 40, opacity: 0 }} transition={{ duration: 0.2 }}>
            <InfoPanel item={item} onClose={() => setInfoOpen(false)} onChanged={onChanged} />
          </motion.aside>
        )}
      </AnimatePresence>
    </motion.div>,
    document.body,
  );
}

/** Two photos side by side, zoomed together. */
export function Compare({ items, onClose }: { items: [GItem, GItem]; onClose: () => void }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);
  return createPortal(
    <div role="dialog" aria-modal="true" aria-label="Compare photos" className="fixed inset-0 z-[60] flex flex-col bg-black text-white">
      <div className="flex items-center gap-2 p-2">
        <ToolButton icon="arrowLeft" label="Close (Esc)" onClick={onClose} />
        <p className="text-sm font-semibold">Compare</p>
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-1 sm:grid-cols-2">
        {items.map((it) => (
          <div key={it.id} className="relative min-h-0">
            <ZoomImage item={it} onZoomChange={() => {}} onSwipe={() => {}} />
            <p className="absolute bottom-2 left-2 rounded-full bg-black/60 px-3 py-1 text-xs">{it.name} · {it.width}×{it.height}</p>
          </div>
        ))}
      </div>
    </div>,
    document.body,
  );
}

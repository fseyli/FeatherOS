import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "../../components/icons";
import { api, errorMessage } from "../../lib/api";
import { EMPTY_RECIPE, extra, G, type Crop, type GItem, type Recipe } from "./api";
import { render } from "./edit";

type Tab = "crop" | "light" | "colour";

const ASPECTS: { label: string; value: number | null | "original" }[] = [
  { label: "Free", value: null },
  { label: "Original", value: "original" },
  { label: "1:1", value: 1 },
  { label: "4:3", value: 4 / 3 },
  { label: "3:2", value: 3 / 2 },
  { label: "16:9", value: 16 / 9 },
  { label: "4:5", value: 4 / 5 },
];

function Slider({ label, value, min, max, step, onChange, icon }: { label: string; value: number; min: number; max: number; step: number; onChange: (v: number) => void; icon: IconName }) {
  return (
    <label className="block py-2.5">
      <span className="mb-1.5 flex items-center gap-2 text-[13px] text-white/85">
        <Icon name={icon} size={15} className="text-white/60" /> {label}
        <span className="ml-auto font-mono text-xs text-white/55">{value > 0 ? "+" : ""}{value.toFixed(step < 0.1 ? 2 : 1)}</span>
        {value !== 0 && <button type="button" onClick={(e) => { e.preventDefault(); onChange(0); }} className="text-xs text-white/55 underline">Reset</button>}
      </span>
      <input type="range" min={min} max={max} step={step} value={value} onChange={(e) => onChange(Number(e.target.value))} onDoubleClick={() => onChange(0)} className="w-full accent-white" />
    </label>
  );
}

/** Crop box over the full frame, in fractions of the frame. */
function CropBox({ crop, ratio, frame, onChange }: { crop: Crop; ratio: number | null; frame: { w: number; h: number }; onChange: (c: Crop) => void }) {
  const drag = useRef<{ mode: string; x: number; y: number; start: Crop } | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const begin = (mode: string) => (e: React.PointerEvent) => {
    e.stopPropagation();
    (e.target as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { mode, x: e.clientX, y: e.clientY, start: crop };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    const host = box.current?.parentElement?.getBoundingClientRect();
    if (!d || !host) return;
    const dx = (e.clientX - d.x) / host.width;
    const dy = (e.clientY - d.y) / host.height;
    let { x, y, w, h } = d.start;
    if (d.mode === "move") {
      x = Math.min(1 - w, Math.max(0, x + dx));
      y = Math.min(1 - h, Math.max(0, y + dy));
    } else {
      if (d.mode.includes("e")) w = Math.min(1 - x, Math.max(0.05, w + dx));
      if (d.mode.includes("s")) h = Math.min(1 - y, Math.max(0.05, h + dy));
      if (d.mode.includes("w")) { const nx = Math.min(x + w - 0.05, Math.max(0, x + dx)); w += x - nx; x = nx; }
      if (d.mode.includes("n")) { const ny = Math.min(y + h - 0.05, Math.max(0, y + dy)); h += y - ny; y = ny; }
      if (ratio) {
        // Keep the aspect in pixels: w·W / (h·H) = ratio.
        const want = (w * frame.w) / ratio / frame.h;
        if (y + want <= 1) h = want;
        else { h = 1 - y; w = (h * frame.h * ratio) / frame.w; }
      }
    }
    onChange({ x, y, w, h });
  };
  const handles = ["nw", "ne", "sw", "se"];
  return (
    <div ref={box} className="absolute" style={{ left: `${crop.x * 100}%`, top: `${crop.y * 100}%`, width: `${crop.w * 100}%`, height: `${crop.h * 100}%`, boxShadow: "0 0 0 9999px rgba(0,0,0,0.55)" }}
      onPointerDown={begin("move")} onPointerMove={move} onPointerUp={() => (drag.current = null)}>
      <div className="pointer-events-none absolute inset-0 border-2 border-white">
        <div className="absolute inset-y-0 left-1/3 w-px bg-white/40" /><div className="absolute inset-y-0 left-2/3 w-px bg-white/40" />
        <div className="absolute inset-x-0 top-1/3 h-px bg-white/40" /><div className="absolute inset-x-0 top-2/3 h-px bg-white/40" />
      </div>
      {handles.map((h) => (
        <span key={h} role="presentation" onPointerDown={begin(h)} onPointerMove={move} onPointerUp={() => (drag.current = null)}
          className="absolute size-5 rounded-full border-2 border-black bg-white" style={{ cursor: `${h}-resize`, left: h.includes("w") ? -10 : undefined, right: h.includes("e") ? -10 : undefined, top: h.includes("n") ? -10 : undefined, bottom: h.includes("s") ? -10 : undefined }} />
      ))}
    </div>
  );
}

export function Editor({ item, onClose, onSaved }: { item: GItem; onClose: () => void; onSaved: (msg: string) => void }) {
  const [recipe, setRecipe] = useState<Recipe>(EMPTY_RECIPE);
  const [saved, setSaved] = useState<Recipe | null>(null);
  const [tab, setTab] = useState<Tab>("light");
  const [ratio, setRatio] = useState<number | null>(null);
  const [img, setImg] = useState<HTMLImageElement | null>(null);
  const [frame, setFrame] = useState({ w: 1, h: 1 });
  const [showOriginal, setShowOriginal] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const raf = useRef(0);

  useEffect(() => {
    void extra(item.id).then((x) => {
      const r = { ...EMPTY_RECIPE, ...(x.edits ?? {}) };
      setRecipe(r);
      setSaved(r);
    }, (e: unknown) => setError(errorMessage(e)));
    const image = new Image();
    image.onload = () => setImg(image);
    image.onerror = () => setError("The preview could not be loaded. Try again after the media engine has finished this photo.");
    image.src = `/api${G}/items/${item.id}/thumb?size=base&v=${item.thumb ?? 0}`;
  }, [item.id, item.thumb]);

  const draw = useCallback(() => {
    if (!img || !canvas.current) return;
    cancelAnimationFrame(raf.current);
    raf.current = requestAnimationFrame(() => {
      if (!canvas.current) return;
      const r = showOriginal ? EMPTY_RECIPE : recipe;
      render(img, r, canvas.current, tab !== "crop");
      const turned = r.rotate === 90 || r.rotate === 270;
      setFrame({ w: turned ? img.naturalHeight : img.naturalWidth, h: turned ? img.naturalWidth : img.naturalHeight });
    });
  }, [img, recipe, showOriginal, tab]);
  useEffect(draw, [draw]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("keydown", onKey);
    const { overflow } = document.body.style;
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = overflow;
    };
  }, [onClose]);

  const set = (patch: Partial<Recipe>) => setRecipe((r) => ({ ...r, ...patch }));
  const crop = recipe.crop ?? { x: 0, y: 0, w: 1, h: 1 };
  const applyRatio = (value: number | null | "original") => {
    const r = value === "original" ? (img ? img.naturalWidth / img.naturalHeight : null) : value;
    setRatio(r);
    if (!r) return;
    let w = 1;
    let h = frame.w / r / frame.h;
    if (h > 1) { h = 1; w = (frame.h * r) / frame.w; }
    set({ crop: { x: (1 - w) / 2, y: (1 - h) / 2, w, h } });
  };
  const changed = JSON.stringify(recipe) !== JSON.stringify(saved);

  const persist = async (r: Recipe | null) => {
    await api(`${G}/items/${item.id}/edits`, { method: "PUT", body: r });
  };
  const run = async (key: string, fn: () => Promise<string>) => {
    setBusy(key);
    setError(null);
    try {
      onSaved(await fn());
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return createPortal(
    <div role="dialog" aria-modal="true" aria-label={`Edit ${item.name}`} className="fixed inset-0 z-[70] flex flex-col bg-[#0b0b0b] text-white lg:flex-row">
      <div className="relative flex min-h-0 flex-1 items-center justify-center p-4 sm:p-8">
        <div className="relative max-h-full max-w-full" style={{ aspectRatio: canvas.current ? `${canvas.current.width}/${canvas.current.height}` : undefined }}>
          <canvas ref={canvas} className="block max-h-[calc(100vh-200px)] max-w-full object-contain lg:max-h-[calc(100vh-64px)]" />
          {tab === "crop" && img && !showOriginal && <CropBox crop={crop} ratio={ratio} frame={frame} onChange={(c) => set({ crop: c.x === 0 && c.y === 0 && c.w >= 0.999 && c.h >= 0.999 ? null : c })} />}
        </div>
        {!img && !error && <p className="absolute text-sm text-white/60">Loading…</p>}
        <button type="button" onPointerDown={() => setShowOriginal(true)} onPointerUp={() => setShowOriginal(false)} onPointerLeave={() => setShowOriginal(false)}
          className="absolute bottom-4 left-4 rounded-full bg-white/12 px-4 py-2 text-xs font-semibold select-none hover:bg-white/20">Hold to compare</button>
      </div>
      <aside className="flex max-h-[50vh] w-full flex-col bg-[#151515] lg:max-h-none lg:w-[360px]">
        <div className="flex items-center gap-2 p-4">
          <button type="button" onClick={onClose} aria-label="Close editor" className="grid size-10 place-items-center rounded-full hover:bg-white/10"><Icon name="close" size={18} /></button>
          <h2 className="font-display text-lg font-bold">Edit</h2>
          <span className="ml-auto text-xs text-white/50">The original stays as it is</span>
        </div>
        <div className="seg seg-dark mx-4" role="tablist">
          {(["crop", "light", "colour"] as const).map((t) => <button key={t} type="button" role="tab" aria-selected={tab === t} onClick={() => setTab(t)}>{t === "crop" ? "Crop & rotate" : t === "light" ? "Light" : "Colour"}</button>)}
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
          {error && <p role="alert" className="mb-3 rounded-xl bg-rose/25 px-3 py-2 text-sm">{error}</p>}
          {tab === "crop" && (
            <>
              <div className="flex gap-2">
                <button type="button" className="btn btn-on-dark flex-1" onClick={() => set({ rotate: (((recipe.rotate + 270) % 360) as Recipe["rotate"]), crop: null })}><Icon name="undo" size={15} /> Left</button>
                <button type="button" className="btn btn-on-dark flex-1" onClick={() => set({ rotate: (((recipe.rotate + 90) % 360) as Recipe["rotate"]), crop: null })}><Icon name="rotate" size={15} /> Right</button>
                <button type="button" className="btn btn-on-dark" aria-pressed={recipe.flipH} aria-label="Flip horizontally" onClick={() => set({ flipH: !recipe.flipH })}><Icon name="flip" size={15} /></button>
                <button type="button" className="btn btn-on-dark" aria-pressed={recipe.flipV} aria-label="Flip vertically" onClick={() => set({ flipV: !recipe.flipV })}><Icon name="flip" size={15} className="rotate-90" /></button>
              </div>
              <Slider label="Straighten" icon="rotate" value={recipe.straighten} min={-45} max={45} step={0.5} onChange={(v) => set({ straighten: v })} />
              <p className="mt-1 mb-2 text-[13px] text-white/85">Aspect</p>
              <div className="flex flex-wrap gap-1.5">
                {ASPECTS.map((a) => (
                  <button key={a.label} type="button" onClick={() => applyRatio(a.value)}
                    className={`rounded-full px-3 py-1.5 text-xs font-semibold ${(a.value === null && ratio === null) || (typeof a.value === "number" && ratio === a.value) ? "bg-white text-black" : "bg-white/10 hover:bg-white/20"}`}>{a.label}</button>
                ))}
              </div>
              {recipe.crop && <button type="button" className="mt-3 text-xs underline" onClick={() => { set({ crop: null }); setRatio(null); }}>Remove crop</button>}
            </>
          )}
          {tab === "light" && (
            <>
              <Slider label="Exposure" icon="sun" value={recipe.exposure} min={-2} max={2} step={0.05} onChange={(v) => set({ exposure: v })} />
              <Slider label="Contrast" icon="contrast" value={recipe.contrast} min={-1} max={1} step={0.02} onChange={(v) => set({ contrast: v })} />
              <Slider label="Highlights" icon="sparkles" value={recipe.highlights} min={-1} max={1} step={0.02} onChange={(v) => set({ highlights: v })} />
              <Slider label="Shadows" icon="moon" value={recipe.shadows} min={-1} max={1} step={0.02} onChange={(v) => set({ shadows: v })} />
            </>
          )}
          {tab === "colour" && (
            <>
              <Slider label="Saturation" icon="droplet" value={recipe.saturation} min={-1} max={1} step={0.02} onChange={(v) => set({ saturation: v })} />
              <Slider label="Warmth" icon="temp" value={recipe.temperature} min={-1} max={1} step={0.02} onChange={(v) => set({ temperature: v })} />
              <Slider label="Tint" icon="droplet" value={recipe.tint} min={-1} max={1} step={0.02} onChange={(v) => set({ tint: v })} />
              <label className="mt-2 flex items-center gap-2.5 text-[13px]"><input type="checkbox" className="size-4 accent-white" checked={recipe.grayscale} onChange={(e) => set({ grayscale: e.target.checked })} /> Black and white</label>
            </>
          )}
        </div>
        <div className="grid grid-cols-2 gap-2 border-t border-white/10 p-4">
          <button type="button" className="btn btn-on-dark" disabled={!!busy || !saved || JSON.stringify(saved) === JSON.stringify(EMPTY_RECIPE)} aria-busy={busy === "revert"}
            onClick={() => void run("revert", async () => { await persist(null); return "Edits removed. The photo shows as it was taken."; })}>Revert to original</button>
          <button type="button" className="btn btn-on-dark" disabled={!!busy || JSON.stringify(recipe) === JSON.stringify(EMPTY_RECIPE)} aria-busy={busy === "export"}
            onClick={() => void run("export", async () => {
              await persist(recipe);
              const r = await api<{ path: string }>(`${G}/items/${item.id}/export`, { method: "POST" });
              return `Saved a copy as ${r.path}`;
            })}><Icon name="download" size={15} /> Export copy</button>
          <button type="button" className="btn col-span-2 bg-white text-black hover:bg-white/90" disabled={!!busy || !changed} aria-busy={busy === "save"}
            onClick={() => void run("save", async () => { await persist(recipe); return "Edits saved. Previews update in a moment."; })}>Save edits</button>
        </div>
      </aside>
    </div>,
    document.body,
  );
}

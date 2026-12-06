import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Icon } from "../../components/icons";
import { errorMessage } from "../../lib/api";
import { browse, formatDuration, monthName, thumbSrc, timeline, wallDate, type Bucket, type Filters, type GItem } from "./api";
import { aspect, estimate, justify } from "./layout";

const GAP = 4;
const DAY_HEAD = 40;
const MONTH_HEAD = 56;
const OVERSCAN = 1600;

function targetFor(width: number) {
  return width < 560 ? 112 : width < 900 ? 160 : 210;
}

interface Section {
  key: string;
  bucket: Bucket | null;
  items: GItem[] | null;
  error: string | null;
}

export interface TimelineHandle {
  /** Items loaded so far, in display order (for the viewer). */
  ordered: GItem[];
}

function useWidth(ref: React.RefObject<HTMLElement | null>) {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => e && setWidth(Math.floor(e.contentRect.width)));
    ro.observe(el);
    setWidth(Math.floor(el.getBoundingClientRect().width));
    return () => ro.disconnect();
  }, [ref]);
  return width;
}

export const Tile = memo(function Tile({
  item, w, h, x, y, selected, selecting, onOpen, onToggle,
}: {
  item: GItem;
  w: number; h: number; x: number; y: number;
  selected: boolean;
  selecting: boolean;
  onOpen: (item: GItem) => void;
  onToggle: (item: GItem, range: boolean) => void;
}) {
  const src = thumbSrc(item);
  const [broken, setBroken] = useState(false);
  return (
    <div className="group absolute" style={{ left: x, top: y, width: w, height: h }}>
      <button
        type="button"
        onClick={(e) => (selecting || e.shiftKey || e.ctrlKey || e.metaKey ? onToggle(item, e.shiftKey) : onOpen(item))}
        className={`relative block size-full overflow-hidden rounded-[10px] bg-[var(--surface-3)] transition-transform duration-200 ease-out focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ink ${selected ? "scale-[0.92] rounded-[14px]" : ""}`}
        aria-label={`${item.mediaType === "video" ? "Video" : "Photo"} ${item.name}, ${wallDate(item.takenAt, { dateStyle: "medium" })}`}
        aria-pressed={selecting ? selected : undefined}
      >
        {src && !broken ? (
          <img src={src} alt="" loading="lazy" decoding="async" draggable={false} onError={() => setBroken(true)} className="size-full object-cover" />
        ) : (
          <span className="grid size-full place-items-center text-muted">
            <Icon name={item.state === 0 ? "clock" : item.mediaType === "video" ? "film" : "image"} size={Math.min(28, h / 3)} />
          </span>
        )}
        {item.mediaType === "video" && (
          <span className="absolute top-1.5 right-1.5 flex items-center gap-1 rounded-full bg-black/55 px-1.5 py-0.5 font-mono text-[10.5px] text-white">
            <Icon name="play" size={10} /> {formatDuration(item.duration)}
          </span>
        )}
        {(item.motion || item.liveVideoId) && (
          <span className="absolute top-1.5 right-1.5 rounded-full bg-black/55 px-1.5 py-0.5 text-[10px] font-semibold tracking-wide text-white">LIVE</span>
        )}
        {item.favorite && (
          <span className="absolute bottom-1.5 left-1.5 text-white drop-shadow"><Icon name="heart" size={15} strokeWidth={2.2} /></span>
        )}
        <span className="pointer-events-none absolute inset-0 bg-gradient-to-b from-black/30 to-transparent to-40% opacity-0 transition-opacity group-hover:opacity-100" />
      </button>
      <button
        type="button"
        onClick={(e) => onToggle(item, e.shiftKey)}
        aria-label={selected ? `Deselect ${item.name}` : `Select ${item.name}`}
        className={`absolute top-1.5 left-1.5 grid size-6 place-items-center rounded-full border-2 transition-opacity ${selected ? "border-ink bg-ink text-white opacity-100" : "border-white/90 bg-black/15 text-transparent opacity-0 group-hover:opacity-100 focus-visible:opacity-100"} ${selecting && !selected ? "opacity-100" : ""}`}
      >
        <Icon name="check" size={13} strokeWidth={2.6} />
      </button>
    </div>
  );
});

function DayBlock({
  items, width, target, selected, selecting, onOpen, onToggle, onToggleMany, label,
}: {
  items: GItem[];
  width: number;
  target: number;
  selected: Set<number>;
  selecting: boolean;
  onOpen: (item: GItem) => void;
  onToggle: (item: GItem, range: boolean) => void;
  onToggleMany: (items: GItem[], on: boolean) => void;
  label: string;
}) {
  const laid = useMemo(() => justify(items.map((i) => aspect(i.width, i.height)), width, target, GAP), [items, width, target]);
  const all = items.every((i) => selected.has(i.id));
  return (
    <div>
      <div className="group/day flex h-10 items-center gap-2">
        <button
          type="button"
          onClick={() => onToggleMany(items, !all)}
          aria-label={all ? `Deselect ${label}` : `Select all from ${label}`}
          className={`grid size-5 place-items-center rounded-full border-2 transition-opacity ${all ? "border-ink bg-ink text-white" : "border-muted/60 text-transparent opacity-0 group-hover/day:opacity-100 focus-visible:opacity-100"} ${selecting ? "opacity-100" : ""}`}
        >
          <Icon name="check" size={11} strokeWidth={2.8} />
        </button>
        <span className="text-[13px] font-semibold text-body">{label}</span>
      </div>
      <div className="relative" style={{ height: laid.height }}>
        {laid.boxes.map((b) => {
          const item = items[b.index]!;
          return <Tile key={item.id} item={item} w={b.w} h={b.h} x={b.x} y={b.y} selected={selected.has(item.id)} selecting={selecting} onOpen={onOpen} onToggle={onToggle} />;
        })}
      </div>
    </div>
  );
}

function groupByDay(items: GItem[]) {
  const days: { key: string; label: string; items: GItem[] }[] = [];
  for (const item of items) {
    const d = item.takenAt ? new Date(item.takenAt * 1000) : null;
    const key = d ? d.toISOString().slice(0, 10) : "unknown";
    let day = days[days.length - 1];
    if (!day || day.key !== key) {
      day = { key, label: d ? wallDate(item.takenAt, { weekday: "short", day: "numeric", month: "short", year: "numeric" }) : "No date", items: [] };
      days.push(day);
    }
    day.items.push(item);
  }
  return days;
}

function sectionHeight(items: GItem[], width: number, target: number) {
  let h = MONTH_HEAD;
  for (const day of groupByDay(items)) {
    h += DAY_HEAD + justify(day.items.map((i) => aspect(i.width, i.height)), width, target, GAP).height + 12;
  }
  return h;
}

export function Timeline({
  filters, selected, onSelection, onOpen, header, empty, flat = false, reloadKey = 0, onTotal, onItems,
}: {
  filters: Filters;
  selected: Set<number>;
  onSelection: (next: Set<number>) => void;
  onOpen: (items: GItem[], index: number) => void;
  header?: ReactNode;
  empty: ReactNode;
  /** One list without month grouping (bin, name sort). */
  flat?: boolean;
  reloadKey?: number;
  onTotal?: (n: number) => void;
  /** Called with the items loaded so far, for selection actions. */
  onItems?: (items: GItem[]) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const width = useWidth(host);
  const target = targetFor(width);
  const [sections, setSections] = useState<Section[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [visible, setVisible] = useState<Set<string>>(new Set());
  const loading = useRef<Set<string>>(new Set());
  const anchor = useRef<number | null>(null);
  const key = JSON.stringify(filters) + flat + reloadKey;

  // Months (or one flat section) for these filters.
  useEffect(() => {
    let live = true;
    setSections(null);
    setError(null);
    loading.current = new Set();
    const run = async () => {
      if (flat) {
        const items: GItem[] = [];
        let offset: number | null = 0;
        while (offset !== null && items.length < 20000) {
          const page = await browse(filters, offset, 1000);
          items.push(...page.items);
          offset = page.nextOffset;
        }
        return [{ key: "all", bucket: null, items, error: null }];
      }
      const buckets = await timeline(filters);
      return buckets.map((b) => ({ key: `${b.year}-${b.month}`, bucket: b, items: null, error: null }));
    };
    run().then(
      (s) => {
        if (!live) return;
        setSections(s);
        onTotal?.(s.reduce((n, x) => n + (x.bucket?.count ?? x.items?.length ?? 0), 0));
      },
      (e: unknown) => live && setError(errorMessage(e)),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  const heights = useMemo(() => {
    if (!sections || !width) return [];
    return sections.map((s) => (s.items ? sectionHeight(s.items, width, target) + (s.bucket ? 0 : -MONTH_HEAD) : MONTH_HEAD + estimate(s.bucket?.count ?? 0, width, target, GAP) + DAY_HEAD * 2));
  }, [sections, width, target]);
  const offsets = useMemo(() => {
    const out: number[] = [];
    let y = 0;
    for (const h of heights) {
      out.push(y);
      y += h;
    }
    return { starts: out, total: y };
  }, [heights]);

  const load = useCallback(async (section: Section, force = false) => {
    if (!section.bucket || (loading.current.has(section.key) && !force)) return;
    loading.current.add(section.key);
    try {
      const items: GItem[] = [];
      let offset: number | null = 0;
      while (offset !== null) {
        const page = await browse({ ...filters, year: section.bucket.year, month: section.bucket.month }, offset, 1000);
        items.push(...page.items);
        offset = page.nextOffset;
      }
      setSections((all) => all?.map((s) => (s.key === section.key ? { ...s, items } : s)) ?? all);
    } catch (e) {
      setSections((all) => all?.map((s) => (s.key === section.key ? { ...s, error: errorMessage(e) } : s)) ?? all);
    }
  }, [filters]);

  // Which sections are near the viewport.
  useEffect(() => {
    if (!sections) return;
    const check = () => {
      const top = (host.current?.getBoundingClientRect().top ?? 0);
      const viewTop = -top - OVERSCAN;
      const viewBottom = -top + window.innerHeight + OVERSCAN;
      const next = new Set<string>();
      sections.forEach((s, i) => {
        const a = offsets.starts[i] ?? 0;
        const b = a + (heights[i] ?? 0);
        if (b >= viewTop && a <= viewBottom) next.add(s.key);
      });
      setVisible((prev) => (prev.size === next.size && [...next].every((k) => prev.has(k)) ? prev : next));
      for (const s of sections) if (next.has(s.key) && !s.items && !s.error) void load(s);
    };
    check();
    window.addEventListener("scroll", check, { passive: true });
    window.addEventListener("resize", check);
    return () => {
      window.removeEventListener("scroll", check);
      window.removeEventListener("resize", check);
    };
  }, [sections, offsets, heights, load]);

  const ordered = useMemo(() => (sections ?? []).flatMap((s) => s.items ?? []), [sections]);
  useEffect(() => onItems?.(ordered), [ordered, onItems]);

  // While the media engine is still making previews, refresh those months now and then.
  useEffect(() => {
    if (!sections?.some((s) => s.items?.some((i) => i.state === 0))) return;
    const t = window.setTimeout(() => {
      for (const s of sections) if (s.items?.some((i) => i.state === 0) && visible.has(s.key)) void load(s, true);
    }, 4000);
    return () => window.clearTimeout(t);
  }, [sections, visible, load]);

  const toggle = useCallback((item: GItem, range: boolean) => {
    const next = new Set(selected);
    if (range && anchor.current !== null) {
      const a = ordered.findIndex((i) => i.id === anchor.current);
      const b = ordered.findIndex((i) => i.id === item.id);
      if (a >= 0 && b >= 0) {
        for (const i of ordered.slice(Math.min(a, b), Math.max(a, b) + 1)) next.add(i.id);
        onSelection(next);
        return;
      }
    }
    if (next.has(item.id)) next.delete(item.id);
    else next.add(item.id);
    anchor.current = item.id;
    onSelection(next);
  }, [selected, ordered, onSelection]);

  const toggleMany = useCallback((items: GItem[], on: boolean) => {
    const next = new Set(selected);
    for (const i of items) {
      if (on) next.add(i.id);
      else next.delete(i.id);
    }
    onSelection(next);
  }, [selected, onSelection]);

  const open = useCallback((item: GItem) => {
    onOpen(ordered, ordered.findIndex((i) => i.id === item.id));
  }, [ordered, onOpen]);

  const selecting = selected.size > 0;

  if (error) return <div ref={host} className="card text-sm text-rose">{error}</div>;
  return (
    <div ref={host} className="relative">
      {header}
      {sections === null && (
        <div className="grid grid-cols-3 gap-1 sm:grid-cols-5 lg:grid-cols-6" aria-busy="true">
          {Array.from({ length: 18 }, (_, i) => <div key={i} className="skeleton aspect-square rounded-[10px]" />)}
        </div>
      )}
      {sections?.length === 0 && empty}
      {sections && sections.length > 0 && width > 0 && (
        <div className="relative pr-0 sm:pr-10" style={{ height: offsets.total }}>
          {sections.map((s, i) => (
            <section key={s.key} className="absolute right-0 left-0 sm:right-10" style={{ top: offsets.starts[i], height: heights[i] }} aria-label={s.bucket ? `${monthName(s.bucket.month)} ${s.bucket.year}` : "Items"}>
              {s.bucket && (
                <div className="flex h-14 items-end gap-3 pb-2">
                  <h3 className="font-display text-[22px] font-bold tracking-tight text-ink">{monthName(s.bucket.month)} <span className="text-muted">{s.bucket.year}</span></h3>
                  <span className="pb-1 font-mono text-xs text-muted">{s.bucket.count.toLocaleString()}</span>
                </div>
              )}
              {s.error && <p className="text-sm text-rose">{s.error}</p>}
              {visible.has(s.key) && s.items &&
                groupByDay(s.items).map((day) => (
                  <div key={day.key} className="mb-3">
                    <DayBlock items={day.items} label={day.label} width={width - (width >= 640 ? 40 : 0)} target={target} selected={selected} selecting={selecting} onOpen={open} onToggle={toggle} onToggleMany={toggleMany} />
                  </div>
                ))}
              {visible.has(s.key) && !s.items && !s.error && <div className="skeleton h-[calc(100%-64px)] rounded-[14px]" />}
            </section>
          ))}
          {!flat && <Scrubber sections={sections} starts={offsets.starts} total={offsets.total} host={host} />}
        </div>
      )}
    </div>
  );
}

/** Year and month rail on the right edge; click or drag to jump. */
function Scrubber({ sections, starts, total, host }: { sections: Section[]; starts: number[]; total: number; host: React.RefObject<HTMLDivElement | null> }) {
  const rail = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<{ y: number; label: string } | null>(null);
  const [drag, setDrag] = useState(false);
  const years = useMemo(() => {
    const seen = new Map<number, number>();
    sections.forEach((s, i) => s.bucket && !seen.has(s.bucket.year) && seen.set(s.bucket.year, starts[i] ?? 0));
    return [...seen.entries()];
  }, [sections, starts]);
  const at = (clientY: number) => {
    const r = rail.current?.getBoundingClientRect();
    if (!r) return null;
    const frac = Math.min(1, Math.max(0, (clientY - r.top) / r.height));
    const y = frac * total;
    let idx = 0;
    starts.forEach((s, i) => { if (s <= y) idx = i; });
    const b = sections[idx]?.bucket;
    return { frac, y, top: starts[idx], label: b ? `${monthName(b.month, "short")} ${b.year}` : "" };
  };
  const jump = (clientY: number) => {
    const p = at(clientY);
    const h = host.current;
    if (!p || !h) return;
    window.scrollTo({ top: window.scrollY + h.getBoundingClientRect().top + (p.top ?? 0) - 80 });
  };
  if (years.length === 0) return null;
  return (
    <div className="pointer-events-none absolute top-0 right-0 bottom-0 hidden w-10 sm:block">
      <div
        ref={rail}
        role="slider"
        aria-label="Jump to a date"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={0}
        tabIndex={0}
        className="pointer-events-auto sticky top-24 h-[calc(100vh-140px)] cursor-ns-resize select-none"
        onPointerDown={(e) => { setDrag(true); e.currentTarget.setPointerCapture(e.pointerId); jump(e.clientY); }}
        onPointerMove={(e) => {
          const p = at(e.clientY);
          if (p) setHover({ y: p.frac * (rail.current?.clientHeight ?? 0), label: p.label });
          if (drag) jump(e.clientY);
        }}
        onPointerUp={() => setDrag(false)}
        onPointerLeave={() => { setHover(null); setDrag(false); }}
      >
        <div className="absolute inset-y-0 right-3 w-px bg-line" />
        {years.map(([year, top]) => (
          <span key={year} className="absolute right-0 -translate-y-1/2 font-mono text-[10.5px] font-semibold text-muted" style={{ top: `${(top / total) * 100}%` }}>{year}</span>
        ))}
        {hover && (
          <span className="absolute right-6 -translate-y-1/2 whitespace-nowrap rounded-full bg-ink px-2.5 py-1 text-[11.5px] font-semibold text-white shadow-lg" style={{ top: hover.y }}>{hover.label}</span>
        )}
      </div>
    </div>
  );
}

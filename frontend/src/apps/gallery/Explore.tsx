import { useEffect, useRef, useState } from "react";
import { Icon, type IconName } from "../../components/icons";
import { EmptyState, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { G, thumbSrc, type Explore as ExploreData, type Filters, type Group, type Memory } from "./api";

function Cover({ g, className = "" }: { g: Group; className?: string }) {
  const src = g.coverThumb ? thumbSrc({ id: g.coverId, thumb: g.coverThumb }) : null;
  return src ? <img src={src} alt="" loading="lazy" className={`size-full object-cover transition-transform duration-500 group-hover:scale-[1.05] ${className}`} /> : <span className="grid size-full place-items-center text-muted"><Icon name="image" size={24} /></span>;
}

const KINDS: { key: string; label: string; icon: IconName; filter: Filters["media"] }[] = [
  { key: "video", label: "Videos", icon: "film", filter: "video" },
  { key: "motion", label: "Live & motion", icon: "play", filter: "motion" },
  { key: "panorama", label: "Panoramas", icon: "columns", filter: "panorama" },
  { key: "raw", label: "RAW", icon: "image", filter: "raw" },
  { key: "screenshot", label: "Screenshots", icon: "monitor", filter: "screenshot" },
];

export function ExploreView({ onFilter }: { onFilter: (f: Filters, title: string) => void }) {
  const [data, setData] = useState<ExploreData | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => void api<ExploreData>(`${G}/explore`).then(setData, (e: unknown) => setError(errorMessage(e))), []);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!data) return <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">{Array.from({ length: 8 }, (_, i) => <div key={i} className="skeleton aspect-[4/3] rounded-[22px]" />)}</div>;
  const nothing = !data.places.length && !data.cameras.length && !data.tags.length && Object.values(data.kinds).every((n) => !n);
  if (nothing) return <EmptyState icon="compass" title="Nothing to explore yet">Places, cameras and kinds of photos appear here once your libraries have been read.</EmptyState>;
  return (
    <div className="space-y-9">
      {data.places.length > 0 && (
        <section>
          <h2 className="mb-3 font-display text-xl font-bold tracking-tight text-ink">Places</h2>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4 2xl:grid-cols-6">
            {data.places.slice(0, 24).map((p) => (
              <button key={p.label} type="button" onClick={() => onFilter({ place: p.label }, p.label)} className="group relative aspect-[4/3] overflow-hidden rounded-[22px] bg-[var(--surface-3)] text-left">
                <Cover g={p} />
                <span className="absolute inset-0 bg-gradient-to-t from-black/70 via-black/10 to-transparent" />
                <span className="absolute right-3 bottom-2.5 left-3 text-white">
                  <span className="block truncate text-[14px] font-semibold">{p.label.split(",")[0]}</span>
                  <span className="block truncate text-xs text-white/75">{p.label.split(",").slice(1).join(",").trim() || " "} · {p.count}</span>
                </span>
              </button>
            ))}
          </div>
        </section>
      )}
      {data.countries.length > 1 && (
        <section>
          <h2 className="mb-3 font-display text-xl font-bold tracking-tight text-ink">Countries</h2>
          <div className="flex flex-wrap gap-2">
            {data.countries.map((c) => (
              <button key={c.label} type="button" onClick={() => onFilter({ country: c.label }, c.label)} className="chip gap-2 bg-surface py-2 pr-3.5 pl-2 text-[13px] ring-1 ring-line hover:bg-[var(--surface-2)]">
                <span className="size-7 overflow-hidden rounded-full"><Cover g={c} /></span>{c.label}<span className="font-mono text-xs text-muted">{c.count}</span>
              </button>
            ))}
          </div>
        </section>
      )}
      <div className="grid gap-6 lg:grid-cols-2">
        <section className="card">
          <h2 className="mb-3 font-display text-lg font-bold text-ink">Kinds</h2>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {KINDS.filter((k) => data.kinds[k.key]).map((k) => (
              <button key={k.key} type="button" onClick={() => onFilter({ media: k.filter }, k.label)} className="flex items-center gap-3 rounded-2xl bg-[var(--surface-2)] p-3 text-left hover:bg-[var(--surface-3)]">
                <span className="grid size-9 place-items-center rounded-xl bg-ink text-white"><Icon name={k.icon} size={16} /></span>
                <span><span className="block text-[13.5px] font-semibold text-ink">{k.label}</span><span className="font-mono text-xs text-muted">{(data.kinds[k.key] ?? 0).toLocaleString()}</span></span>
              </button>
            ))}
            {KINDS.every((k) => !data.kinds[k.key]) && <p className="col-span-full text-sm text-muted">Only regular photos so far.</p>}
          </div>
        </section>
        <section className="card">
          <h2 className="mb-3 font-display text-lg font-bold text-ink">Cameras</h2>
          {data.cameras.length === 0 ? <p className="text-sm text-muted">No camera details found in your photos.</p> : (
            <ul className="divide-y divide-line">
              {data.cameras.slice(0, 8).map((c) => (
                <li key={c.label}>
                  <button type="button" onClick={() => onFilter({ camera: c.label }, c.label)} className="group flex w-full items-center gap-3 py-2 text-left">
                    <span className="size-9 flex-none overflow-hidden rounded-xl bg-[var(--surface-3)]"><Cover g={c} /></span>
                    <span className="min-w-0 flex-1 truncate text-[13.5px] font-semibold text-ink">{c.label}</span>
                    <span className="font-mono text-xs text-muted">{c.count}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
      {data.tags.length > 0 && (
        <section>
          <h2 className="mb-3 font-display text-xl font-bold tracking-tight text-ink">Tags</h2>
          <div className="flex flex-wrap gap-2">
            {data.tags.map((t) => (
              <button key={t.name} type="button" onClick={() => onFilter({ tag: t.name }, `#${t.name}`)} className="chip bg-surface px-3.5 py-2 text-[13px] ring-1 ring-line hover:bg-[var(--surface-2)]">
                <Icon name="tag" size={13} /> {t.name} <span className="font-mono text-xs text-muted">{t.count}</span>
              </button>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

/** "On this day" and trips, as a horizontal strip above the timeline. */
export function MemoriesStrip({ onOpen }: { onOpen: (m: Memory) => void }) {
  const [list, setList] = useState<Memory[]>([]);
  const strip = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const now = new Date();
    const today = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    void api<Memory[]>(`${G}/memories?today=${today}`).then(setList, () => setList([]));
  }, []);
  if (!list.length) return null;
  return (
    <section aria-label="Memories" className="mb-6">
      <div ref={strip} className="-mx-1 flex snap-x gap-3 overflow-x-auto px-1 pb-1 [scrollbar-width:none]">
        {list.map((m) => {
          const cover = m.items[0];
          const src = cover && thumbSrc(cover, "preview");
          return (
            <button key={`${m.kind}-${m.from}`} type="button" onClick={() => onOpen(m)} className="group relative aspect-[3/4] w-36 flex-none snap-start overflow-hidden rounded-[22px] bg-ink text-left sm:w-44">
              {src && <img src={src} alt="" loading="lazy" className="size-full object-cover opacity-90 transition-transform duration-700 group-hover:scale-[1.06]" />}
              <span className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/10 to-transparent" />
              <span className="absolute right-3 bottom-3 left-3 text-white">
                <span className="block text-[11px] font-semibold tracking-wide text-white/70 uppercase">{m.kind === "trip" ? "Trip" : "On this day"}</span>
                <span className="block font-display text-[17px] leading-tight font-bold">{m.title}</span>
                <span className="block truncate text-xs text-white/75">{m.subtitle}</span>
              </span>
            </button>
          );
        })}
      </div>
    </section>
  );
}

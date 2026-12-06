import { useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { EmptyState, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { bulk, G, thumbSrc, wallDate, type GItem } from "./api";

interface DupGroup { kind: "exact" | "similar"; items: GItem[] }

/** Review groups of copies. Nothing is removed unless you choose it. */
export function DuplicatesView({ onOpen }: { onOpen: (items: GItem[], index: number) => void }) {
  const [groups, setGroups] = useState<DupGroup[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [keep, setKeep] = useState<Record<number, number>>({});
  const [busy, setBusy] = useState<number | null>(null);
  const [done, setDone] = useState<string | null>(null);

  const load = () => void api<{ groups: DupGroup[] }>(`${G}/duplicates`).then((r) => {
    setGroups(r.groups);
    // Suggest keeping the largest, highest-resolution copy (the server sorts it first).
    setKeep(Object.fromEntries(r.groups.map((g, i) => [i, g.items[0]!.id])));
  }, (e: unknown) => setError(errorMessage(e)));
  useEffect(load, []);

  const resolve = async (i: number, g: DupGroup) => {
    setBusy(i);
    setError(null);
    try {
      const others = g.items.filter((x) => x.id !== keep[i]).map((x) => x.id);
      const r = await bulk(others, "trash");
      setDone(`${r.done} copy${r.done === 1 ? "" : "ies"} moved to the recycle bin. You can restore them from there.`);
      setGroups((all) => all?.filter((_, j) => j !== i) ?? all);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  const ignore = async (i: number, g: DupGroup) => {
    setBusy(i);
    try {
      await api(`${G}/duplicates/ignore`, { method: "POST", body: { ids: g.items.map((x) => x.id) } });
      setGroups((all) => all?.filter((_, j) => j !== i) ?? all);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  if (error && !groups) return <Notice tone="error">{error}</Notice>;
  if (!groups) return <div className="space-y-4">{[0, 1].map((i) => <div key={i} className="skeleton h-56 rounded-[28px]" />)}</div>;
  return (
    <div className="space-y-5">
      <div>
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">Duplicates</h2>
        <p className="text-sm text-muted">Exact copies have identical bytes. Similar photos look alike (resized, re-saved or lightly edited) and need your eye. Only photos in libraries you own are compared.</p>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {done && <Notice tone="ok">{done}</Notice>}
      {groups.length === 0 && <EmptyState icon="copy" title="No duplicates found">Previews are compared as they are made, so new uploads are checked automatically.</EmptyState>}
      {groups.map((g, i) => (
        <section key={g.items.map((x) => x.id).join("-")} className="card">
          <div className="mb-3 flex flex-wrap items-center gap-2">
            <span className={`chip ${g.kind === "exact" ? "bg-ink text-surface" : "bg-amber-soft text-amber-ink"}`}>{g.kind === "exact" ? "Exact copies" : "Similar"}</span>
            <span className="text-sm text-muted">{g.items.length} items · choose the one to keep</span>
            <span className="flex-1" />
            <button type="button" className="btn btn-secondary" disabled={busy !== null} onClick={() => void ignore(i, g)}>Not duplicates</button>
            <button type="button" className="btn btn-primary" disabled={busy !== null} aria-busy={busy === i} onClick={() => void resolve(i, g)}><Icon name="trash" size={15} /> Keep one, bin {g.items.length - 1}</button>
          </div>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
            {g.items.map((it, j) => {
              const chosen = keep[i] === it.id;
              const src = thumbSrc(it, "preview");
              return (
                <div key={it.id} className={`overflow-hidden rounded-2xl ring-2 transition ${chosen ? "ring-ink" : "ring-transparent"}`}>
                  <button type="button" onClick={() => onOpen(g.items, j)} className="block aspect-square w-full bg-[var(--surface-3)]" aria-label={`Open ${it.name}`}>
                    {src && <img src={src} alt="" loading="lazy" className="size-full object-contain" />}
                  </button>
                  <label className="flex cursor-pointer items-start gap-2 bg-[var(--surface-2)] p-2.5 text-xs">
                    <input type="radio" name={`keep-${i}`} checked={chosen} onChange={() => setKeep({ ...keep, [i]: it.id })} className="mt-0.5 accent-ink" />
                    <span className="min-w-0">
                      <span className="block truncate font-semibold text-ink">{it.name}</span>
                      <span className="text-muted">{it.width}×{it.height} · {formatBytes(it.size)}<br />{wallDate(it.takenAt, { dateStyle: "medium" })}</span>
                    </span>
                  </label>
                </div>
              );
            })}
          </div>
        </section>
      ))}
    </div>
  );
}

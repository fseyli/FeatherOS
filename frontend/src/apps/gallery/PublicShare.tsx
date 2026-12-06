import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { FeatherMark, Icon } from "../../components/icons";
import { formatDuration, wallDate } from "./api";
import { aspect, justify } from "./layout";

interface Item {
  id: number;
  name: string;
  mediaType: "image" | "video";
  width: number | null;
  height: number | null;
  duration: number | null;
  takenAt: number | null;
  thumb: number | null;
  place: string | null;
}

interface Share {
  title: string;
  owner: string;
  allowDownload: boolean;
  expiresAt: number | null;
  items: Item[];
}

/** The page someone without an account sees when they open a Gallery link. */
export function PublicShare({ token }: { token: string }) {
  const keyName = `feather-share-${token}`;
  const [key, setKey] = useState<string | null>(() => sessionStorage.getItem(keyName));
  const [share, setShare] = useState<Share | null>(null);
  const [locked, setLocked] = useState<string | null>(null);
  const [missing, setMissing] = useState(false);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [width, setWidth] = useState(0);
  const grid = useRef<HTMLDivElement>(null);
  const base = `/api/v1/public/gallery/${token}`;
  const q = key ? `?key=${encodeURIComponent(key)}` : "";

  useEffect(() => {
    void fetch(`${base}${q}`).then(async (r) => {
      if (r.status === 401) {
        const body = (await r.json()) as { title: string };
        setLocked(body.title);
        setShare(null);
      } else if (!r.ok) setMissing(true);
      else {
        setLocked(null);
        setShare((await r.json()) as Share);
      }
    }, () => setMissing(true));
  }, [base, q]);

  useLayoutEffect(() => {
    const el = grid.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => e && setWidth(Math.floor(e.contentRect.width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, [share]);

  useEffect(() => {
    document.title = share?.title ?? locked ?? "Shared photos";
  }, [share, locked]);

  useEffect(() => {
    if (open === null || !share) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(null);
      if (e.key === "ArrowRight") setOpen((i) => (i !== null && i < share.items.length - 1 ? i + 1 : i));
      if (e.key === "ArrowLeft") setOpen((i) => (i !== null && i > 0 ? i - 1 : i));
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open, share]);

  const unlock = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const r = await fetch(`${base}/unlock`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ password }) });
    if (r.ok) {
      const { key: k } = (await r.json()) as { key: string };
      sessionStorage.setItem(keyName, k);
      setKey(k);
    } else if (r.status === 429) setError("Too many wrong passwords. Try again in 15 minutes.");
    else setError("That password is not right.");
  };

  const asset = (id: number, what: "thumb" | "preview" | "file" | "video") => `${base}/items/${id}/${what}${q}`;

  if (missing) {
    return (
      <div className="grid min-h-screen place-items-center bg-[var(--surface-2)] p-6 text-center">
        <div><FeatherMark size={34} tone="onLight" className="mx-auto" /><h1 className="mt-4 font-display text-2xl font-bold">This link is not available</h1><p className="mt-1 text-sm text-muted">It may have expired or been turned off by the person who shared it.</p></div>
      </div>
    );
  }
  if (locked !== null) {
    return (
      <div className="grid min-h-screen place-items-center bg-[var(--surface-2)] p-6">
        <form onSubmit={unlock} className="w-full max-w-sm rounded-[28px] bg-panel p-8 text-center text-white">
          <span className="mx-auto grid size-12 place-items-center rounded-2xl bg-white/10"><Icon name="lock" size={22} /></span>
          <h1 className="mt-4 font-display text-xl font-bold">{locked}</h1>
          <p className="mt-1 text-sm text-white/65">Enter the password you were given.</p>
          {error && <p role="alert" className="mt-3 text-sm text-rose-200">{error}</p>}
          <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} aria-label="Password" autoFocus className="mt-4 w-full rounded-xl bg-white/10 px-3.5 py-2.5 text-white focus:bg-white/15 focus:outline-none" />
          <button type="submit" disabled={!password} className="btn mt-3 w-full bg-white text-black hover:bg-white/90">Open</button>
        </form>
      </div>
    );
  }
  if (!share) return <div className="grid min-h-screen place-items-center text-sm text-muted">Loading…</div>;

  const target = width < 560 ? 120 : 220;
  const laid = justify(share.items.map((i) => aspect(i.width, i.height)), width || 1, target, 4);
  const current = open !== null ? share.items[open] : null;

  return (
    <div className="min-h-screen bg-[var(--surface-2)]">
      <header className="mx-auto flex max-w-7xl flex-wrap items-center gap-3 px-4 pt-8 pb-5 sm:px-8">
        <span className="grid size-11 place-items-center rounded-2xl bg-ink"><FeatherMark size={22} /></span>
        <div className="min-w-0 flex-1">
          <h1 className="truncate font-display text-2xl font-extrabold tracking-tight text-ink sm:text-3xl">{share.title}</h1>
          <p className="text-sm text-muted">Shared by {share.owner} · {share.items.length} item{share.items.length === 1 ? "" : "s"}{share.expiresAt ? ` · available until ${new Date(share.expiresAt * 1000).toLocaleDateString(undefined, { dateStyle: "medium" })}` : ""}</p>
        </div>
      </header>
      <main className="mx-auto max-w-7xl px-4 pb-16 sm:px-8">
        <div ref={grid} className="relative" style={{ height: laid.height }}>
          {width > 0 && laid.boxes.map((b) => {
            const it = share.items[b.index]!;
            return (
              <button key={it.id} type="button" onClick={() => setOpen(b.index)} className="absolute overflow-hidden rounded-[10px] bg-[var(--surface-3)]" style={{ left: b.x, top: b.y, width: b.w, height: b.h }} aria-label={`Open ${it.name}`}>
                {it.thumb && <img src={asset(it.id, "thumb")} alt="" loading="lazy" className="size-full object-cover" />}
                {it.mediaType === "video" && <span className="absolute top-1.5 right-1.5 flex items-center gap-1 rounded-full bg-black/55 px-1.5 py-0.5 font-mono text-[10.5px] text-white"><Icon name="play" size={10} /> {formatDuration(it.duration)}</span>}
              </button>
            );
          })}
        </div>
        <p className="mt-10 text-center text-xs text-muted">Shared from Feather OS, a home server. Photos stay on the owner's server.</p>
      </main>
      {current && open !== null && (
        <div role="dialog" aria-modal="true" aria-label={current.name} className="fixed inset-0 z-50 flex flex-col bg-black text-white">
          <div className="flex items-center gap-2 p-2">
            <button type="button" onClick={() => setOpen(null)} aria-label="Close" className="grid size-10 place-items-center rounded-full hover:bg-white/12"><Icon name="arrowLeft" size={19} /></button>
            <p className="min-w-0 flex-1 truncate text-sm">{wallDate(current.takenAt, { dateStyle: "long" })}{current.place ? ` · ${current.place}` : ""}</p>
            {share.allowDownload && <a href={asset(current.id, "file")} download className="grid size-10 place-items-center rounded-full hover:bg-white/12" aria-label="Download"><Icon name="download" size={19} /></a>}
          </div>
          <div className="relative grid min-h-0 flex-1 place-items-center p-2">
            {current.mediaType === "video"
              ? <video key={current.id} src={asset(current.id, "video")} controls autoPlay playsInline poster={current.thumb ? asset(current.id, "preview") : undefined} className="max-h-full max-w-full" />
              : <img key={current.id} src={asset(current.id, "preview")} alt={current.name} className="max-h-full max-w-full object-contain" />}
            {open > 0 && <button type="button" aria-label="Previous" onClick={() => setOpen(open - 1)} className="absolute top-1/2 left-2 grid size-12 -translate-y-1/2 place-items-center rounded-full bg-black/40 hover:bg-black/70"><Icon name="chevronLeft" size={24} /></button>}
            {open < share.items.length - 1 && <button type="button" aria-label="Next" onClick={() => setOpen(open + 1)} className="absolute top-1/2 right-2 grid size-12 -translate-y-1/2 place-items-center rounded-full bg-black/40 hover:bg-black/70"><Icon name="chevronRight" size={24} /></button>}
          </div>
        </div>
      )}
    </div>
  );
}

import { useEffect, useState, type FormEvent } from "react";
import { Icon } from "../../components/icons";
import { ConfirmDialog, EmptyState, Modal, Notice, type ConfirmRequest } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { G, thumbSrc, type Album, type Rule, type Rules } from "./api";

const FIELDS: { field: string; label: string; kind: "text" | "number" | "type" | "bool" | "date" | "month" }[] = [
  { field: "camera", label: "Camera contains", kind: "text" },
  { field: "place", label: "Place contains", kind: "text" },
  { field: "country", label: "Country is", kind: "text" },
  { field: "name", label: "File name contains", kind: "text" },
  { field: "tag", label: "Has tag", kind: "text" },
  { field: "year", label: "Year is", kind: "number" },
  { field: "month", label: "Month is", kind: "month" },
  { field: "after", label: "Taken on or after", kind: "date" },
  { field: "before", label: "Taken on or before", kind: "date" },
  { field: "rating", label: "Rating at least", kind: "number" },
  { field: "type", label: "Kind is", kind: "type" },
  { field: "favorite", label: "Is a favourite", kind: "bool" },
];

const TYPES = [["image", "Photos"], ["video", "Videos"], ["raw", "RAW"], ["screenshot", "Screenshots"], ["panorama", "Panoramas"], ["motion", "Live and motion photos"]] as const;

export function AlbumCover({ album, className = "" }: { album: Album; className?: string }) {
  const src = album.coverItemId && album.coverThumb ? thumbSrc({ id: album.coverItemId, thumb: album.coverThumb }) : null;
  return (
    <span className={`block overflow-hidden bg-[var(--surface-3)] ${className}`}>
      {src ? <img src={src} alt="" loading="lazy" className="size-full object-cover transition-transform duration-500 group-hover:scale-[1.04]" /> : <span className="grid size-full place-items-center text-muted"><Icon name={album.smart ? "sparkles" : "album"} size={28} /></span>}
    </span>
  );
}

export function AlbumsView({ onOpen, onNew }: { onOpen: (id: number) => void; onNew: (smart: boolean) => void }) {
  const [albums, setAlbums] = useState<Album[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => void api<Album[]>(`${G}/albums`).then(setAlbums, (e: unknown) => setError(errorMessage(e))), []);
  const mine = albums?.filter((a) => a.role === "owner") ?? [];
  const shared = albums?.filter((a) => a.role !== "owner") ?? [];
  const grid = (list: Album[]) => (
    <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5">
      {list.map((a) => (
        <button key={a.id} type="button" onClick={() => onOpen(a.id)} className="group text-left">
          <AlbumCover album={a} className="aspect-square rounded-[22px]" />
          <p className="mt-2 flex items-center gap-1.5 truncate text-[14px] font-semibold text-ink">
            {a.smart && <Icon name="sparkles" size={14} className="flex-none text-muted" />}{a.name}
          </p>
          <p className="text-xs text-muted">{a.count.toLocaleString()} item{a.count === 1 ? "" : "s"}{a.role !== "owner" ? ` · ${a.ownerName}` : a.memberCount ? ` · shared with ${a.memberCount}` : ""}</p>
        </button>
      ))}
    </div>
  );
  return (
    <div className="space-y-8">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-display text-2xl font-bold tracking-tight text-ink">Albums</h2>
        <span className="flex-1" />
        <button type="button" className="btn btn-secondary" onClick={() => onNew(true)}><Icon name="sparkles" size={16} /> Smart album</button>
        <button type="button" className="btn btn-primary" onClick={() => onNew(false)}><Icon name="plus" size={16} /> New album</button>
      </div>
      {error && <Notice tone="error">{error}</Notice>}
      {albums === null && <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">{[0, 1, 2, 3].map((i) => <div key={i} className="skeleton aspect-square rounded-[22px]" />)}</div>}
      {albums?.length === 0 && (
        <EmptyState icon="album" title="No albums yet" action={<button type="button" className="btn btn-primary" onClick={() => onNew(false)}>Create an album</button>}>
          Albums group photos without copying them. Smart albums fill themselves from rules such as a camera, a place or a year.
        </EmptyState>
      )}
      {mine.length > 0 && grid(mine)}
      {shared.length > 0 && (
        <section>
          <h3 className="mb-3 text-[15px] font-bold text-ink">Shared with you</h3>
          {grid(shared)}
        </section>
      )}
    </div>
  );
}

function RuleRow({ rule, onChange, onRemove }: { rule: Rule; onChange: (r: Rule) => void; onRemove: () => void }) {
  const def = FIELDS.find((f) => f.field === rule.field) ?? FIELDS[0]!;
  const dateValue = typeof rule.value === "number" ? new Date(rule.value * 1000).toISOString().slice(0, 10) : "";
  return (
    <div className="flex flex-wrap items-end gap-2 rounded-2xl bg-[var(--surface-2)] p-2.5">
      <label className="field min-w-40 flex-1"><span className="sr-only">Rule</span>
        <select value={rule.field} onChange={(e) => {
          const next = FIELDS.find((f) => f.field === e.target.value) ?? FIELDS[0]!;
          onChange({ field: next.field, value: next.kind === "bool" ? true : next.kind === "type" ? "image" : next.kind === "number" || next.kind === "month" ? 1 : "" });
        }}>
          {FIELDS.map((f) => <option key={f.field} value={f.field}>{f.label}</option>)}
        </select>
      </label>
      <label className="field min-w-32 flex-1"><span className="sr-only">Value</span>
        {def.kind === "text" && <input value={String(rule.value)} onChange={(e) => onChange({ ...rule, value: e.target.value })} maxLength={120} required />}
        {def.kind === "number" && <input type="number" value={Number(rule.value)} min={def.field === "rating" ? 1 : 1900} max={def.field === "rating" ? 5 : 2999} onChange={(e) => onChange({ ...rule, value: Number(e.target.value) })} />}
        {def.kind === "month" && <select value={Number(rule.value)} onChange={(e) => onChange({ ...rule, value: Number(e.target.value) })}>{Array.from({ length: 12 }, (_, i) => <option key={i} value={i + 1}>{new Date(Date.UTC(2000, i, 1)).toLocaleString(undefined, { month: "long", timeZone: "UTC" })}</option>)}</select>}
        {def.kind === "date" && <input type="date" value={dateValue} onChange={(e) => onChange({ ...rule, value: Math.round(Date.parse(`${e.target.value}T${def.field === "before" ? "23:59:59" : "00:00:00"}Z`) / 1000) })} required />}
        {def.kind === "type" && <select value={String(rule.value)} onChange={(e) => onChange({ ...rule, value: e.target.value })}>{TYPES.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>}
        {def.kind === "bool" && <select value={String(rule.value)} onChange={(e) => onChange({ ...rule, value: e.target.value === "true" })}><option value="true">Yes</option><option value="false">No</option></select>}
      </label>
      <button type="button" onClick={onRemove} aria-label="Remove rule" className="mb-1 grid size-9 place-items-center rounded-full text-muted hover:bg-[var(--surface-3)]"><Icon name="close" size={16} /></button>
    </div>
  );
}

export function AlbumEditor({ album, smart, open, onClose, onSaved }: { album?: Album | null; smart: boolean; open: boolean; onClose: () => void; onSaved: (id: number) => void }) {
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [sort, setSort] = useState("taken_desc");
  const [rules, setRules] = useState<Rules>({ match: "all", rules: [{ field: "camera", value: "" }] });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isSmart = album ? album.smart : smart;
  useEffect(() => {
    if (!open) return;
    setName(album?.name ?? "");
    setDescription(album?.description ?? "");
    setSort(album?.sort ?? "taken_desc");
    setRules(album?.rules ?? { match: "all", rules: [{ field: "camera", value: "" }] });
    setError(null);
  }, [open, album]);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const body = { name, description, sort, ...(isSmart ? { rules } : {}) };
      if (album) {
        await api(`${G}/albums/${album.id}`, { method: "PUT", body });
        onSaved(album.id);
      } else {
        const r = await api<{ id: number }>(`${G}/albums`, { method: "POST", body: { name, description, ...(isSmart ? { rules } : {}) } });
        if (sort !== "taken_desc") await api(`${G}/albums/${r.id}`, { method: "PUT", body: { sort } });
        onSaved(r.id);
      }
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title={album ? "Edit album" : isSmart ? "New smart album" : "New album"} subtitle={isSmart ? "Photos that match the rules appear by themselves, now and later." : undefined} width={620}>
      <form onSubmit={save} className="flex flex-col gap-3.5">
        {error && <Notice tone="error">{error}</Notice>}
        <label className="field">Name<input value={name} onChange={(e) => setName(e.target.value)} maxLength={100} required autoFocus /></label>
        <label className="field">Description<textarea value={description} onChange={(e) => setDescription(e.target.value)} maxLength={2000} rows={2} /></label>
        <label className="field">Order<select value={sort} onChange={(e) => setSort(e.target.value)}><option value="taken_desc">Newest first</option><option value="taken_asc">Oldest first</option><option value="added_desc">Recently added</option></select></label>
        {isSmart && (
          <fieldset className="flex flex-col gap-2">
            <legend className="mb-2 flex items-center gap-2 text-[13px] font-semibold text-ink">
              Include photos that match
              <select value={rules.match} onChange={(e) => setRules({ ...rules, match: e.target.value as "all" | "any" })} className="rounded-lg border border-line bg-surface px-2 py-1 text-[13px]">
                <option value="all">all rules</option><option value="any">any rule</option>
              </select>
            </legend>
            {rules.rules.map((r, i) => (
              <RuleRow key={i} rule={r} onChange={(next) => setRules({ ...rules, rules: rules.rules.map((x, j) => (j === i ? next : x)) })}
                onRemove={() => setRules({ ...rules, rules: rules.rules.filter((_, j) => j !== i) })} />
            ))}
            {rules.rules.length < 12 && <button type="button" className="btn btn-secondary self-start" onClick={() => setRules({ ...rules, rules: [...rules.rules, { field: "place", value: "" }] })}><Icon name="plus" size={15} /> Add rule</button>}
          </fieldset>
        )}
        <button type="submit" className="btn btn-primary self-end" disabled={busy || (isSmart && rules.rules.length === 0)} aria-busy={busy}>{album ? "Save" : "Create album"}</button>
      </form>
    </Modal>
  );
}

interface Person { id: number; username: string; displayName: string | null }

export function MembersDialog({ album, open, onClose, onSaved }: { album: Album; open: boolean; onClose: () => void; onSaved: () => void }) {
  const [people, setPeople] = useState<Person[] | null>(null);
  const [roles, setRoles] = useState<Record<number, "" | "viewer" | "contributor">>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!open) return;
    void api<Person[]>(`${G}/users`).then(setPeople, (e: unknown) => setError(errorMessage(e)));
    setRoles(Object.fromEntries((album.members ?? []).map((m) => [m.userId, m.role])));
  }, [open, album]);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${G}/albums/${album.id}/members`, { method: "PUT", body: Object.entries(roles).filter(([, r]) => r).map(([id, role]) => ({ userId: Number(id), role })) });
      onSaved();
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Share with people on this server" subtitle="Viewers can look and download. Contributors can also add their own photos." width={520}
      footer={<button type="button" className="btn btn-primary" onClick={() => void save()} disabled={busy} aria-busy={busy}>Save</button>}>
      {error && <Notice tone="error">{error}</Notice>}
      {people === null ? <div className="skeleton h-20 rounded-2xl" /> : people.length === 0 ? <p className="py-6 text-center text-sm text-muted">There are no other accounts on this server yet.</p> : (
        <ul className="divide-y divide-line">
          {people.map((p) => (
            <li key={p.id} className="flex items-center gap-3 py-2.5">
              <span className="grid size-9 place-items-center rounded-full bg-ink text-xs font-bold text-white uppercase">{p.username.slice(0, 2)}</span>
              <span className="min-w-0 flex-1 truncate text-[14px] font-semibold text-ink">{p.displayName || p.username}</span>
              <select value={roles[p.id] ?? ""} onChange={(e) => setRoles({ ...roles, [p.id]: e.target.value as "" | "viewer" | "contributor" })} aria-label={`Access for ${p.username}`} className="rounded-xl border border-line bg-surface px-2.5 py-1.5 text-[13px]">
                <option value="">No access</option><option value="viewer">Viewer</option><option value="contributor">Contributor</option>
              </select>
            </li>
          ))}
        </ul>
      )}
    </Modal>
  );
}

export function AlbumHeader({ id, onBack, onDeleted, onShare, reloadKey, onChanged }: {
  id: number;
  onBack: () => void;
  onDeleted: () => void;
  onShare: (album: Album) => void;
  reloadKey: number;
  onChanged: () => void;
}) {
  const [album, setAlbum] = useState<Album | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [edit, setEdit] = useState(false);
  const [members, setMembers] = useState(false);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const load = () => void api<Album>(`${G}/albums/${id}`).then(setAlbum, (e: unknown) => setError(errorMessage(e)));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(load, [id, reloadKey]);
  if (error) return <Notice tone="error">{error}</Notice>;
  if (!album) return <div className="skeleton h-28 rounded-[28px]" />;
  const owner = album.role === "owner";
  return (
    <div className="mb-6 flex flex-col gap-4 rounded-[28px] bg-panel p-5 text-white sm:flex-row sm:items-center">
      <button type="button" onClick={onBack} aria-label="All albums" className="grid size-10 flex-none place-items-center rounded-full bg-white/10 hover:bg-white/20"><Icon name="arrowLeft" size={18} /></button>
      <AlbumCover album={album} className="hidden size-20 flex-none rounded-2xl sm:block" />
      <div className="min-w-0 flex-1">
        <h2 className="flex items-center gap-2 font-display text-2xl font-bold tracking-tight">{album.smart && <Icon name="sparkles" size={18} />}{album.name}</h2>
        {album.description && <p className="mt-0.5 text-sm text-white/70">{album.description}</p>}
        <p className="mt-1 text-xs text-white/55">
          {album.count.toLocaleString()} items · {owner ? "yours" : `${album.ownerName}'s album, you're a ${album.role}`}
          {album.members && album.members.length > 0 && ` · shared with ${album.members.map((m) => m.username).join(", ")}`}
          {album.smart && album.rules && ` · ${album.rules.rules.length} rule${album.rules.rules.length === 1 ? "" : "s"}`}
        </p>
      </div>
      {owner && (
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn btn-on-dark" onClick={() => setMembers(true)}><Icon name="users" size={16} /> People</button>
          <button type="button" className="btn btn-on-dark" onClick={() => onShare(album)}><Icon name="link" size={16} /> Link</button>
          <button type="button" className="btn btn-on-dark" onClick={() => setEdit(true)}><Icon name="edit" size={16} /> Edit</button>
          <button type="button" className="btn btn-on-dark" aria-label="Delete album" onClick={() => setConfirm({
            title: `Delete “${album.name}”?`, body: "The album is removed. The photos stay in your libraries.", confirmLabel: "Delete album", danger: true,
            run: async () => { await api(`${G}/albums/${album.id}`, { method: "DELETE" }); onDeleted(); },
          })}><Icon name="trash" size={16} /></button>
        </div>
      )}
      <AlbumEditor album={album} smart={album.smart} open={edit} onClose={() => setEdit(false)} onSaved={() => { load(); onChanged(); }} />
      <MembersDialog album={album} open={members} onClose={() => setMembers(false)} onSaved={load} />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

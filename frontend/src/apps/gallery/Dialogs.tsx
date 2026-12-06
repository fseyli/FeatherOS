import { ShareReceipts } from "../../components/InsightCards";
import { useEffect, useState, type FormEvent } from "react";
import { Icon } from "../../components/icons";
import { Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { useAuth } from "../../store/auth";
import { bulk, G, thumbSrc, type Album, type GallerySettings, type ShareLink } from "./api";
import { gallerySettings } from "./InfoPanel";

function useAlbums(open: boolean) {
  const [albums, setAlbums] = useState<Album[] | null>(null);
  useEffect(() => {
    if (open) void api<Album[]>(`${G}/albums`).then(setAlbums, () => setAlbums([]));
  }, [open]);
  return albums;
}

export function AlbumPicker({ ids, open, onClose, onDone }: { ids: number[]; open: boolean; onClose: () => void; onDone: (msg: string) => void }) {
  const albums = useAlbums(open);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const writable = (albums ?? []).filter((a) => !a.smart && a.role !== "viewer");

  const add = async (album: Album) => {
    setBusy(true);
    setError(null);
    try {
      const r = await api<{ added: number }>(`${G}/albums/${album.id}/items`, { method: "POST", body: { ids } });
      onDone(`${r.added} added to ${album.name}`);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const create = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api(`${G}/albums`, { method: "POST", body: { name, itemIds: ids } });
      onDone(`Album “${name.trim()}” created`);
      setName("");
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Add to album" subtitle={`${ids.length} item${ids.length === 1 ? "" : "s"}. Photos are not copied; albums only point to them.`} width={520}>
      {error && <Notice tone="error">{error}</Notice>}
      <form onSubmit={create} className="flex gap-2">
        <label className="field min-w-0 flex-1">
          <span className="sr-only">New album name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="New album name" maxLength={100} />
        </label>
        <button type="submit" className="btn btn-primary self-end" disabled={!name.trim() || busy} aria-busy={busy}><Icon name="plus" size={16} /> Create</button>
      </form>
      <ul className="mt-4 max-h-80 space-y-1 overflow-y-auto">
        {albums === null && <li className="skeleton h-14 rounded-2xl" />}
        {albums !== null && writable.length === 0 && <li className="py-6 text-center text-sm text-muted">No albums yet. Name one above.</li>}
        {writable.map((a) => (
          <li key={a.id}>
            <button type="button" onClick={() => void add(a)} disabled={busy} className="flex w-full items-center gap-3 rounded-2xl p-2 text-left hover:bg-[var(--surface-2)]">
              <span className="size-11 flex-none overflow-hidden rounded-xl bg-[var(--surface-3)]">
                {a.coverItemId && a.coverThumb ? <img src={thumbSrc({ id: a.coverItemId, thumb: a.coverThumb }) ?? ""} alt="" className="size-full object-cover" /> : <span className="grid size-full place-items-center text-muted"><Icon name="album" size={18} /></span>}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[14px] font-semibold text-ink">{a.name}</span>
                <span className="text-xs text-muted">{a.count} items{a.role === "contributor" ? ` · ${a.ownerName}'s album` : ""}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </Modal>
  );
}

export function TagDialog({ ids, open, onClose, onDone }: { ids: number[]; open: boolean; onClose: () => void; onDone: (msg: string) => void }) {
  const [tag, setTag] = useState("");
  const [tags, setTags] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (open) void api<string[]>(`${G}/tags`).then(setTags, () => {});
  }, [open]);
  const run = async (action: "tagAdd" | "tagRemove") => {
    setBusy(true);
    setError(null);
    try {
      const r = await bulk(ids, action, tag.trim());
      onDone(`${action === "tagAdd" ? "Tagged" : "Untagged"} ${r.done} item(s)${r.skipped ? `; ${r.skipped} you can't change` : ""}`);
      setTag("");
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Tag" subtitle={`${ids.length} selected`} width={460}
      footer={<>
        <button type="button" className="btn btn-secondary" disabled={!tag.trim() || busy} onClick={() => void run("tagRemove")}>Remove tag</button>
        <button type="button" className="btn btn-primary" disabled={!tag.trim() || busy} aria-busy={busy} onClick={() => void run("tagAdd")}>Add tag</button>
      </>}>
      {error && <Notice tone="error">{error}</Notice>}
      <label className="field">Tag
        <input value={tag} onChange={(e) => setTag(e.target.value)} list="gallery-bulk-tags" maxLength={48} autoFocus />
      </label>
      <datalist id="gallery-bulk-tags">{tags.map((t) => <option key={t} value={t} />)}</datalist>
    </Modal>
  );
}

export function LocationDialog({ ids, open, onClose, onDone }: { ids: number[]; open: boolean; onClose: () => void; onDone: (msg: string) => void }) {
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const [lat, lon] = value.split(",").map((v) => Number(v.trim()));
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) {
      setError("Enter latitude and longitude, for example 38.7139, -9.1394");
      return;
    }
    try {
      const r = await bulk(ids, "location", { lat, lon });
      onDone(`Location set on ${r.done} item(s)`);
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Set location" subtitle="Copy coordinates from any map. The place name is looked up on this server." width={460}>
      <form onSubmit={save} className="flex flex-col gap-3">
        {error && <Notice tone="error">{error}</Notice>}
        <label className="field">Latitude, longitude
          <input value={value} onChange={(e) => setValue(e.target.value)} placeholder="38.7139, -9.1394" autoFocus />
        </label>
        <button type="submit" className="btn btn-primary self-end">Save location</button>
      </form>
    </Modal>
  );
}

export function ShareDialog({ ids, albumId, title, open, onClose }: { ids: number[]; albumId?: number; title: string; open: boolean; onClose: () => void }) {
  const [name, setName] = useState(title);
  const [password, setPassword] = useState("");
  const [expiry, setExpiry] = useState("");
  const [allowDownload, setAllowDownload] = useState(true);
  const [stripLocation, setStripLocation] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [link, setLink] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (open) {
      setName(title);
      setLink(null);
      setError(null);
      setCopied(false);
    }
  }, [open, title]);
  const create = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const days = Number(expiry);
      const r = await api<{ token: string }>(`${G}/shares`, {
        method: "POST",
        body: {
          title: name, albumId, itemIds: albumId ? [] : ids, password: password || undefined,
          expiresAt: days ? Math.round(Date.now() / 1000) + days * 86400 : undefined, allowDownload, stripLocation,
        },
      });
      setLink(`${location.origin}${location.pathname}#/s/${r.token}`);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Share a link" subtitle={albumId ? "Anyone with the link can see this album, including photos added later." : `Anyone with the link can see ${ids.length} item${ids.length === 1 ? "" : "s"}.`} width={520}>
      {error && <Notice tone="error">{error}</Notice>}
      {link ? (
        <div className="flex flex-col gap-3">
          <Notice tone="ok">Link created. Copy it now: for safety it is not shown again.</Notice>
          <div className="flex gap-2">
            <input readOnly value={link} aria-label="Share link" className="min-w-0 flex-1 rounded-xl border border-line bg-surface px-3 py-2 font-mono text-xs" onFocus={(e) => e.currentTarget.select()} />
            <button type="button" className="btn btn-primary" onClick={() => void navigator.clipboard?.writeText(link).then(() => setCopied(true))}><Icon name={copied ? "check" : "copy"} size={16} /> {copied ? "Copied" : "Copy"}</button>
          </div>
          <p className="text-xs text-muted">People outside your network can open it only if this server is reachable from the internet.</p>
        </div>
      ) : (
        <form onSubmit={create} className="grid gap-3.5 sm:grid-cols-2">
          <label className="field sm:col-span-2">Title<input value={name} onChange={(e) => setName(e.target.value)} maxLength={120} required /></label>
          <label className="field">Password (optional)<input type="password" value={password} onChange={(e) => setPassword(e.target.value)} minLength={6} autoComplete="new-password" /></label>
          <label className="field">Expires
            <select value={expiry} onChange={(e) => setExpiry(e.target.value)}>
              <option value="">Never</option><option value="1">After 1 day</option><option value="7">After 7 days</option><option value="30">After 30 days</option><option value="90">After 90 days</option>
            </select>
          </label>
          <label className="flex items-center gap-2.5 text-[13px] text-body sm:col-span-2"><input type="checkbox" className="size-4 accent-teal" checked={allowDownload} onChange={(e) => setAllowDownload(e.target.checked)} /> Allow downloading originals</label>
          <label className="flex items-center gap-2.5 text-[13px] text-body sm:col-span-2"><input type="checkbox" className="size-4 accent-teal" checked={stripLocation} onChange={(e) => setStripLocation(e.target.checked)} /> Remove location from shared photos and videos</label>
          <div className="sm:col-span-2"><button type="submit" className="btn btn-primary" disabled={busy || !name.trim()} aria-busy={busy}><Icon name="link" size={16} /> Create link</button></div>
        </form>
      )}
    </Modal>
  );
}

export function LinksDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [links, setLinks] = useState<ShareLink[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => void api<ShareLink[]>(`${G}/shares`).then(setLinks, (e: unknown) => setError(errorMessage(e)));
  useEffect(() => {
    if (open) load();
  }, [open]);
  const revoke = async (id: number) => {
    try {
      await api(`${G}/shares/${id}`, { method: "DELETE" });
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const date = (t: number | null) => (t ? new Date(t * 1000).toLocaleDateString(undefined, { dateStyle: "medium" }) : "—");
  return (
    <Modal open={open} onClose={onClose} title="Shared links" subtitle="Links you created. Turning one off takes effect at once." width={640}>
      {error && <Notice tone="error">{error}</Notice>}
      {links === null ? <div className="skeleton h-24 rounded-2xl" /> : links.length === 0 ? <p className="py-8 text-center text-sm text-muted">You have not shared any links yet.</p> : (
        <ul className="divide-y divide-line">
          {links.map((l) => (
            <li key={l.id} className="flex items-center gap-3 py-3">
              <span className={`grid size-9 flex-none place-items-center rounded-xl ${l.revokedAt ? "bg-[var(--surface-3)] text-muted" : "bg-ink text-white"}`}><Icon name="link" size={16} /></span>
              <div className="min-w-0 flex-1">
                <p className="truncate text-[14px] font-semibold text-ink">{l.title}{l.revokedAt && <span className="ml-2 text-xs font-normal text-muted">Turned off</span>}</p>
                <p className="text-xs text-muted">{l.albumId ? "Album" : `${l.itemCount} items`} · {l.views} view{l.views === 1 ? "" : "s"} · created {date(l.createdAt)}{l.expiresAt ? ` · expires ${date(l.expiresAt)}` : ""}{l.hasPassword ? " · password" : ""}{l.stripLocation ? " · no location" : ""}</p>
                <ShareReceipts kind="gallery" id={l.id} />
              </div>
              {!l.revokedAt && <button type="button" className="btn btn-secondary" onClick={() => void revoke(l.id)}>Turn off</button>}
            </li>
          ))}
        </ul>
      )}
    </Modal>
  );
}

export function SettingsDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [s, setS] = useState<GallerySettings | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  useEffect(() => {
    if (open) void gallerySettings(true).then(setS, (e: unknown) => setMsg({ tone: "error", text: errorMessage(e) }));
  }, [open]);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!s) return;
    setBusy(true);
    try {
      setS(await api<GallerySettings>(`${G}/settings`, { method: "PUT", body: s }));
      void gallerySettings(true);
      setMsg({ tone: "ok", text: "Gallery settings saved." });
    } catch (err) {
      setMsg({ tone: "error", text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open={open} onClose={onClose} title="Gallery settings" width={560}>
      {msg && <Notice tone={msg.tone}>{msg.text}</Notice>}
      {!isAdmin && <Notice tone="info">Only an administrator can change these settings.</Notice>}
      {s && (
        <form onSubmit={save} className="grid gap-3.5">
          <label className="field">Map
            <select value={s.mapProvider} disabled={!isAdmin} onChange={(e) => setS({ ...s, mapProvider: e.target.value as GallerySettings["mapProvider"] })}>
              <option value="none">Off (no map, no outside requests)</option>
              <option value="osm">OpenStreetMap (tiles load from tile.openstreetmap.org)</option>
              <option value="custom">My own tile server</option>
            </select>
          </label>
          {s.mapProvider === "osm" && <Notice tone="warn">Map tiles come from OpenStreetMap's servers. They see which areas you look at and your IP address, but not your photos. Suitable for light personal use under their tile usage policy.</Notice>}
          {s.mapProvider === "custom" && (
            <>
              <label className="field">Tile address<input value={s.mapUrl} disabled={!isAdmin} onChange={(e) => setS({ ...s, mapUrl: e.target.value })} placeholder="http://192.168.1.10:8081/tiles/{z}/{x}/{y}.png" /></label>
              <label className="field">Attribution<input value={s.mapAttribution} disabled={!isAdmin} onChange={(e) => setS({ ...s, mapAttribution: e.target.value })} placeholder="© OpenStreetMap contributors" /></label>
            </>
          )}
          <label className="field">Keep items in the recycle bin for
            <select value={s.trashDays} disabled={!isAdmin} onChange={(e) => setS({ ...s, trashDays: Number(e.target.value) })}>
              {[7, 14, 30, 60, 90, 180, 365].map((d) => <option key={d} value={d}>{d} days</option>)}
            </select>
          </label>
          {isAdmin && <button type="submit" className="btn btn-primary justify-self-start" disabled={busy} aria-busy={busy}>Save</button>}
        </form>
      )}
    </Modal>
  );
}

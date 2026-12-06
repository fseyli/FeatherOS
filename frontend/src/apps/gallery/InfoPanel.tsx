import { useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { href } from "../../lib/router";
import { extra, G, info, wallDate, type Extra, type GItem, type GallerySettings, type Info } from "./api";

let settingsCache: Promise<GallerySettings> | null = null;
export function gallerySettings(refresh = false) {
  if (!settingsCache || refresh) settingsCache = api<GallerySettings>(`${G}/settings`);
  return settingsCache;
}

export function tileUrl(s: GallerySettings | null) {
  if (!s || s.mapProvider === "none") return null;
  return s.mapProvider === "osm" ? "https://tile.openstreetmap.org/{z}/{x}/{y}.png" : s.mapUrl;
}

export function attribution(s: GallerySettings | null) {
  if (!s) return "";
  return s.mapProvider === "osm" ? "© OpenStreetMap contributors" : s.mapAttribution;
}

/** One map tile around a point, with a pin. */
function MiniMap({ lat, lon, settings }: { lat: number; lon: number; settings: GallerySettings | null }) {
  const template = tileUrl(settings);
  if (!template) return null;
  const z = 13;
  const n = 2 ** z;
  const xf = ((lon + 180) / 360) * n;
  const rad = (lat * Math.PI) / 180;
  const yf = ((1 - Math.log(Math.tan(rad) + 1 / Math.cos(rad)) / Math.PI) / 2) * n;
  const tx = Math.floor(xf);
  const ty = Math.floor(yf);
  const tiles = [-1, 0, 1].flatMap((dy) => [-1, 0, 1].map((dx) => ({ dx, dy, src: template.replace("{z}", String(z)).replace("{x}", String(tx + dx)).replace("{y}", String(ty + dy)) })));
  // Show the 768×768 block centred on the point inside a 320×160 window.
  const offX = 160 - (256 + (xf - tx) * 256);
  const offY = 80 - (256 + (yf - ty) * 256);
  return (
    <div className="relative mt-3 h-40 overflow-hidden rounded-2xl bg-white/5">
      <div className="absolute" style={{ left: offX, top: offY, width: 768, height: 768 }}>
        {tiles.map((t) => <img key={`${t.dx},${t.dy}`} src={t.src} alt="" loading="lazy" referrerPolicy="no-referrer" className="absolute size-64" style={{ left: (t.dx + 1) * 256, top: (t.dy + 1) * 256 }} />)}
      </div>
      <span className="absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-full text-rose drop-shadow"><Icon name="mapPin" size={26} strokeWidth={2.2} /></span>
      <span className="absolute right-1.5 bottom-1 rounded bg-black/60 px-1.5 text-[9.5px] text-white/80">{attribution(settings)}</span>
    </div>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex gap-3 py-2 text-[13px]">
      <span className="w-20 flex-none text-white/50">{label}</span>
      <span className="min-w-0 flex-1 break-words text-white/90">{children}</span>
    </div>
  );
}

function toInputValue(secs: number | null) {
  return secs === null ? "" : new Date(secs * 1000).toISOString().slice(0, 16);
}

export function InfoPanel({ item, onClose, onChanged }: { item: GItem; onClose: () => void; onChanged: (item: GItem) => void }) {
  const [data, setData] = useState<Info | null>(null);
  const [more, setMore] = useState<Extra | null>(null);
  const [settings, setSettings] = useState<GallerySettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [caption, setCaption] = useState("");
  const [tag, setTag] = useState("");
  const [allTags, setAllTags] = useState<string[]>([]);
  const [editDate, setEditDate] = useState<string | null>(null);
  const [editLoc, setEditLoc] = useState<string | null>(null);

  const reload = () => {
    Promise.all([info(item.id), extra(item.id)]).then(([i, x]) => {
      setData(i);
      setMore(x);
      setCaption(x.caption ?? "");
    }, (e: unknown) => setError(errorMessage(e)));
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(reload, [item.id, item.thumb]);
  useEffect(() => {
    void gallerySettings().then(setSettings, () => {});
    void api<string[]>(`${G}/tags`).then(setAllTags, () => {});
  }, []);

  const save = async (body: Record<string, unknown>) => {
    setError(null);
    try {
      await api(`${G}/items/${item.id}/meta`, { method: "PUT", body });
      if (typeof body.rating === "number") onChanged({ ...item, rating: body.rating || null });
      reload();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const camera = data && [data.cameraMake, data.cameraModel].filter(Boolean).join(" ");
  const exposure = data && [data.fNumber && `ƒ/${data.fNumber}`, data.exposure, data.focalLength && `${Math.round(data.focalLength)} mm`, data.iso && `ISO ${data.iso}`].filter(Boolean);
  const canEdit = more?.canEdit ?? false;
  const mp = data?.width && data.height ? ((data.width * data.height) / 1e6).toFixed(1) : null;

  return (
    <div className="p-5">
      <div className="flex items-center justify-between">
        <h2 className="font-display text-lg font-bold">Details</h2>
        <button type="button" onClick={onClose} aria-label="Close details" className="grid size-9 place-items-center rounded-full hover:bg-white/10"><Icon name="close" size={18} /></button>
      </div>
      {error && <p role="alert" className="mt-3 rounded-xl bg-rose/20 px-3 py-2 text-sm text-rose-100">{error}</p>}
      {!data || !more ? (
        <div className="mt-4 space-y-3">{[0, 1, 2].map((i) => <div key={i} className="h-12 animate-pulse rounded-xl bg-white/5" />)}</div>
      ) : (
        <>
          {canEdit ? (
            <textarea value={caption} onChange={(e) => setCaption(e.target.value)} onBlur={() => caption !== (more.caption ?? "") && void save({ caption })}
              placeholder="Add a caption" rows={2} maxLength={2000} aria-label="Caption"
              className="mt-4 w-full resize-none rounded-xl bg-white/6 px-3 py-2.5 text-[13.5px] text-white placeholder:text-white/40 focus:bg-white/10 focus:outline-none" />
          ) : more.caption ? <p className="mt-4 text-[13.5px] text-white/90">{more.caption}</p> : null}

          <div className="mt-3 flex items-center gap-1" role="radiogroup" aria-label="Rating">
            {[1, 2, 3, 4, 5].map((n) => (
              <button key={n} type="button" disabled={!canEdit} role="radio" aria-checked={(more.rating ?? 0) === n} aria-label={`${n} star${n > 1 ? "s" : ""}`}
                onClick={() => void save({ rating: (more.rating ?? 0) === n ? 0 : n })}
                className={`grid size-8 place-items-center rounded-full disabled:cursor-default ${(more.rating ?? 0) >= n ? "text-amber" : "text-white/25 hover:text-white/60"}`}>
                <Icon name="star" size={18} strokeWidth={(more.rating ?? 0) >= n ? 2.6 : 1.8} />
              </button>
            ))}
          </div>

          <div className="mt-3 divide-y divide-white/8">
            <Row label="Taken">
              {editDate !== null ? (
                <span className="flex flex-wrap items-center gap-2">
                  <input type="datetime-local" value={editDate} onChange={(e) => setEditDate(e.target.value)} className="rounded-lg bg-white/10 px-2 py-1 text-white [color-scheme:dark]" />
                  <button type="button" className="text-xs font-semibold underline" onClick={() => { const t = Date.parse(`${editDate}:00Z`); if (!Number.isNaN(t)) void save({ takenAt: Math.round(t / 1000) }); setEditDate(null); }}>Save</button>
                  <button type="button" className="text-xs text-white/60 underline" onClick={() => setEditDate(null)}>Cancel</button>
                </span>
              ) : (
                <>
                  {wallDate(data.takenAt, { dateStyle: "full", timeStyle: "short" })}
                  {data.dateSource === "file" && <span className="block text-xs text-white/45">From the file date (no camera date)</span>}
                  {canEdit && (
                    <span className="mt-1 flex gap-3 text-xs">
                      <button type="button" className="underline" onClick={() => setEditDate(toInputValue(data.takenAt))}>Change</button>
                      {more.manualDate && <button type="button" className="underline" onClick={() => void save({ resetDate: true })}>Use the file's date</button>}
                    </span>
                  )}
                </>
              )}
            </Row>
            {camera && <Row label="Camera">{camera}{data.lens && <span className="block text-white/60">{data.lens}</span>}{exposure && exposure.length > 0 && <span className="mt-1 flex flex-wrap gap-1">{exposure.map((e) => <span key={String(e)} className="rounded-full bg-white/8 px-2 py-0.5 font-mono text-[11px]">{e}</span>)}</span>}</Row>}
            <Row label="File">
              {data.name}
              <span className="block text-white/55">{[data.width && data.height && `${data.width} × ${data.height}`, mp && `${mp} MP`, formatBytes(data.size)].filter(Boolean).join(" · ")}</span>
              <span className="block font-mono text-[11px] text-white/45">{data.libraryName} / {data.relativePath}</span>
            </Row>
            {data.video && <Row label="Video">{[data.video.videoCodec?.toUpperCase(), data.video.audioCodec?.toUpperCase(), data.video.hdr && "HDR"].filter(Boolean).join(" · ")}</Row>}
            <Row label="Place">
              {editLoc !== null ? (
                <span className="flex flex-wrap items-center gap-2">
                  <input value={editLoc} onChange={(e) => setEditLoc(e.target.value)} placeholder="38.7139, -9.1394" aria-label="Latitude, longitude" className="w-44 rounded-lg bg-white/10 px-2 py-1 font-mono text-xs text-white" />
                  <button type="button" className="text-xs font-semibold underline" onClick={() => {
                    const [lat, lon] = editLoc.split(",").map((v) => Number(v.trim()));
                    if (Number.isFinite(lat) && Number.isFinite(lon)) void save({ location: { lat, lon } });
                    else setError("Enter latitude and longitude, for example 38.7139, -9.1394");
                    setEditLoc(null);
                  }}>Save</button>
                  <button type="button" className="text-xs text-white/60 underline" onClick={() => setEditLoc(null)}>Cancel</button>
                </span>
              ) : (
                <>
                  {data.place ?? (data.lat !== null ? "Unnamed place" : "No location")}
                  {data.lat !== null && data.lon !== null && <span className="block font-mono text-[11px] text-white/45">{data.lat.toFixed(5)}, {data.lon.toFixed(5)}</span>}
                  {canEdit && (
                    <span className="mt-1 flex flex-wrap gap-3 text-xs">
                      <button type="button" className="underline" onClick={() => setEditLoc(data.lat !== null && data.lon !== null ? `${data.lat.toFixed(5)}, ${data.lon.toFixed(5)}` : "")}>{data.lat !== null ? "Change" : "Add location"}</button>
                      {data.lat !== null && <button type="button" className="underline" onClick={() => void save({ clearLocation: true })}>Remove</button>}
                      {more.manualLocation && <button type="button" className="underline" onClick={() => void save({ resetLocation: true })}>Use the file's location</button>}
                    </span>
                  )}
                </>
              )}
              {data.lat !== null && data.lon !== null && editLoc === null && <MiniMap lat={data.lat} lon={data.lon} settings={settings} />}
            </Row>
            <Row label="Tags">
              <span className="flex flex-wrap gap-1.5">
                {more.tags.map((t) => (
                  <span key={t} className="flex items-center gap-1 rounded-full bg-white/10 py-0.5 pr-1 pl-2.5 text-xs">
                    {t}
                    {canEdit && <button type="button" aria-label={`Remove tag ${t}`} onClick={() => void save({ tags: more.tags.filter((x) => x !== t) })} className="grid size-4 place-items-center rounded-full hover:bg-white/20"><Icon name="close" size={10} /></button>}
                  </span>
                ))}
                {canEdit && (
                  <form onSubmit={(e) => { e.preventDefault(); const t = tag.trim(); if (t && !more.tags.includes(t)) void save({ tags: [...more.tags, t] }); setTag(""); }}>
                    <input value={tag} onChange={(e) => setTag(e.target.value)} list="gallery-tags" placeholder="Add tag" aria-label="Add tag" maxLength={48}
                      className="w-24 rounded-full bg-white/6 px-2.5 py-0.5 text-xs text-white placeholder:text-white/40 focus:w-32 focus:bg-white/12 focus:outline-none" />
                    <datalist id="gallery-tags">{allTags.map((t) => <option key={t} value={t} />)}</datalist>
                  </form>
                )}
                {!canEdit && more.tags.length === 0 && <span className="text-white/45">None</span>}
              </span>
            </Row>
            {more.albums.length > 0 && (
              <Row label="Albums">
                <span className="flex flex-wrap gap-1.5">{more.albums.map((a) => <a key={a.id} href={`${href("gallery")}/album/${a.id}`} className="rounded-full bg-white/10 px-2.5 py-0.5 text-xs hover:bg-white/20">{a.name}</a>)}</span>
              </Row>
            )}
            {data.error && <Row label="Note"><span className="text-amber">{data.error}</span></Row>}
          </div>
          {!canEdit && <p className="mt-4 text-xs text-white/45">Only the library owner can change these details.</p>}
          {more.liveVideoId && <p className="mt-3 text-xs text-white/55"><Icon name="play" size={12} className="mr-1 inline" />Live Photo: press play at the top to see the clip.</p>}
          {item.edited && <p className="mt-2 text-xs text-white/55">Shown with your edits. The original file is unchanged.</p>}
        </>
      )}
    </div>
  );
}

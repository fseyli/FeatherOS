import { lazy, Suspense, useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { HelpButton } from "../components/HelpGuide";
import { Icon, type IconName } from "../components/icons";
import { ConfirmDialog, EmptyState, Notice, type ConfirmRequest } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { nativeApps } from "../lib/nativeApps";
import { useRouteRest } from "../lib/router";
import { AlbumEditor, AlbumHeader, AlbumsView } from "./gallery/Albums";
import { bulk, G, originalSrc, type Album, type Filters, type GItem, type Memory, type View } from "./gallery/api";
import { AlbumPicker, LinksDialog, LocationDialog, SettingsDialog, ShareDialog, TagDialog } from "./gallery/Dialogs";
import { DuplicatesView } from "./gallery/Duplicates";
import { Editor } from "./gallery/Editor";
import { ExploreView, MemoriesStrip } from "./gallery/Explore";
import { Timeline } from "./gallery/Timeline";
import { UploadDialog, UploadPill } from "./gallery/Upload";
import { Compare, Viewer } from "./gallery/Viewer";
import { LibraryManagement } from "./media/MediaControls";
import { useLibrary } from "./media/media";

const MapView = lazy(() => import("./gallery/MapView"));

type Section = "photos" | "explore" | "map" | "albums" | "album" | "favorites" | "archive" | "hidden" | "duplicates" | "trash" | "library";

const NAV: { id: Section; label: string; icon: IconName }[] = [
  { id: "photos", label: "Photos", icon: "image" },
  { id: "explore", label: "Explore", icon: "compass" },
  { id: "map", label: "Map", icon: "map" },
  { id: "albums", label: "Albums", icon: "album" },
  { id: "favorites", label: "Favourites", icon: "heart" },
  { id: "archive", label: "Archive", icon: "archive" },
  { id: "hidden", label: "Hidden", icon: "lock" },
  { id: "duplicates", label: "Duplicates", icon: "copy" },
  { id: "trash", label: "Recycle bin", icon: "trash" },
];

function go(path: string) {
  location.hash = `#/gallery${path}`;
}

function parse(rest: string): { section: Section; id: number | null } {
  const [first = "", second] = rest.split("/").filter(Boolean);
  const section = (["explore", "map", "albums", "album", "favorites", "archive", "hidden", "duplicates", "trash", "library"].includes(first) ? first : "photos") as Section;
  return { section, id: second ? Number(second) || null : null };
}

function HiddenGate({ onUnlocked }: { onUnlocked: () => void }) {
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api(`${G}/unlock`, { method: "POST", body: { password } });
      onUnlocked();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form onSubmit={submit} className="mx-auto mt-10 flex max-w-sm flex-col items-center gap-4 rounded-[28px] bg-panel p-8 text-center text-white">
      <span className="grid size-12 place-items-center rounded-2xl bg-white/10"><Icon name="lock" size={22} /></span>
      <div>
        <h2 className="font-display text-xl font-bold">Hidden photos</h2>
        <p className="mt-1 text-sm text-white/65">Enter your account password to see them. They lock again after 10 minutes.</p>
      </div>
      {error && <p role="alert" className="text-sm text-rose-200">{error}</p>}
      <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" aria-label="Password" autoFocus
        className="w-full rounded-xl bg-white/10 px-3.5 py-2.5 text-white placeholder:text-white/40 focus:bg-white/15 focus:outline-none" placeholder="Password" />
      <button type="submit" className="btn w-full bg-white text-black hover:bg-white/90" disabled={!password || busy} aria-busy={busy}>Unlock</button>
    </form>
  );
}

export function Gallery() {
  const rest = useRouteRest();
  const { section, id } = parse(rest);
  const libraryModel = useLibrary("gallery");
  const [scoped, setScoped] = useState<{ filters: Filters; title: string } | null>(null);
  const [search, setSearch] = useState("");
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [reloadKey, setReloadKey] = useState(0);
  const [total, setTotal] = useState<number | null>(null);
  const [viewer, setViewer] = useState<{ items: GItem[]; index: number } | null>(null);
  const [viewerDirty, setViewerDirty] = useState(false);
  const [editing, setEditing] = useState<GItem | null>(null);
  const [compare, setCompare] = useState<[GItem, GItem] | null>(null);
  const [dialog, setDialog] = useState<null | "album" | "tag" | "location" | "share" | "links" | "settings" | "upload" | "newAlbum" | "newSmart">(null);
  const [shareTarget, setShareTarget] = useState<{ ids: number[]; albumId?: number; title: string }>({ ids: [], title: "" });
  const [dialogIds, setDialogIds] = useState<number[]>([]);
  const [notice, setNotice] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const [unlocked, setUnlocked] = useState(false);
  const [loadedItems, setLoadedItems] = useState<Map<number, GItem>>(new Map());

  // Leaving a section clears its selection and any scoped results.
  useEffect(() => {
    setSelected(new Set());
    setScoped(null);
    setTotal(null);
  }, [section, id]);

  // Search as you type, after a short pause.
  useEffect(() => {
    const t = window.setTimeout(() => setQuery(search.trim()), 300);
    return () => window.clearTimeout(t);
  }, [search]);

  const reload = useCallback(() => setReloadKey((k) => k + 1), []);
  const say = useCallback((text: string, tone: "ok" | "error" = "ok") => setNotice({ tone, text }), []);

  const view: View = section === "favorites" ? "favorites" : section === "archive" ? "archive" : section === "hidden" ? "hidden" : section === "trash" ? "trash" : "timeline";
  const filters: Filters = useMemo(() => {
    const base: Filters = { view };
    if (section === "album" && id) base.album = id;
    if (section === "library" && id) base.library = id;
    if (scoped) Object.assign(base, scoped.filters);
    if (query) base.q = query;
    return base;
  }, [view, section, id, scoped, query]);

  const onItems = useCallback((items: GItem[]) => setLoadedItems(new Map(items.map((i) => [i.id, i]))), []);
  const openViewer = useCallback((items: GItem[], index: number) => {
    setLoadedItems(new Map(items.map((i) => [i.id, i])));
    setViewer({ items, index });
  }, []);
  const closeViewer = useCallback(() => {
    setViewer(null);
    if (viewerDirty) {
      reload();
      setViewerDirty(false);
    }
  }, [viewerDirty, reload]);

  const ids = [...selected];
  const selItems = ids.map((i) => loadedItems.get(i)).filter((x): x is GItem => Boolean(x));

  const runBulk = async (action: Parameters<typeof bulk>[1], value: unknown, done: string) => {
    try {
      const r = await bulk(ids, action, value);
      say(`${done} ${r.done} item${r.done === 1 ? "" : "s"}${r.skipped ? ` (${r.skipped} skipped: only the library owner can change them)` : ""}`);
      setSelected(new Set());
      reload();
    } catch (e) {
      say(errorMessage(e), "error");
    }
  };

  const openDialog = (d: NonNullable<typeof dialog>, list = ids) => {
    setDialogIds(list);
    setDialog(d);
  };

  const openMemory = (m: Memory) => setScoped({ filters: { from: m.from, to: m.to }, title: `${m.title} · ${m.subtitle}` });

  const download = () => {
    if (ids.length > 20) {
      say("Download up to 20 items at a time, or use Feather Files for whole folders.", "error");
      return;
    }
    ids.forEach((i, n) => window.setTimeout(() => {
      const a = document.createElement("a");
      a.href = originalSrc(i, true);
      a.download = "";
      document.body.append(a);
      a.click();
      a.remove();
    }, n * 400));
  };

  const timelineHeader = section === "photos" && !scoped && !query ? <MemoriesStrip onOpen={openMemory} /> : null;
  const emptyText: Record<string, [string, string]> = {
    photos: ["No photos yet", "Add a folder under Libraries, or upload from this device. New files in library folders appear by themselves."],
    favorites: ["No favourites yet", "Tap the heart on a photo to keep it here."],
    archive: ["Nothing archived", "Archived photos leave the timeline but stay in albums and search."],
    hidden: ["Nothing hidden", "Hidden photos only appear here, behind your password."],
    trash: ["The recycle bin is empty", "Removed photos wait here before they are deleted for good."],
    album: ["This album is empty", "Select photos in the timeline and choose Add to album."],
    library: ["Nothing in this library yet", "Scan the library, or wait for new files to be picked up."],
  };
  const [emptyTitle, emptyBody] = query || scoped ? ["Nothing matches", "Try other words: file names, places, cameras, tags and captions are searched."] : emptyText[section] ?? emptyText.photos!;

  const showTimeline = ["photos", "favorites", "archive", "trash", "album", "library"].includes(section) || (section === "hidden" && unlocked) || scoped !== null;
  const heading = scoped?.title ?? (query ? `Results for “${query}”` : section === "library" ? libraryModel.libraries.find((l) => l.id === id)?.name ?? "Library" : NAV.find((n) => n.id === section)?.label ?? "Photos");

  return (
    <div className="native-app-page mt-8 space-y-5 pb-28">
      <header className="flex flex-wrap items-center gap-3">
        <span className={`flex size-12 shrink-0 items-center justify-center rounded-2xl ${nativeApps.gallery.tone}`}><Icon name={nativeApps.gallery.icon} size={25} /></span>
        <span className="flex items-center gap-2.5"><h1 className="font-display text-3xl font-extrabold tracking-tight sm:text-4xl">Gallery</h1><HelpButton topic="gallery" /></span>
        <form role="search" className="order-last w-full sm:order-none sm:ml-4 sm:w-auto sm:flex-1 sm:max-w-md" onSubmit={(e) => e.preventDefault()}>
          <label className="flex items-center gap-2 rounded-full bg-surface px-4 py-2.5 ring-1 ring-line focus-within:ring-ink">
            <Icon name="search" size={17} className="text-muted" />
            <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Search places, cameras, tags, names…" aria-label="Search Gallery" className="min-w-0 flex-1 bg-transparent text-[14px] outline-none" />
            {search && <button type="button" aria-label="Clear search" onClick={() => setSearch("")} className="text-muted"><Icon name="close" size={15} /></button>}
          </label>
        </form>
        <span className="flex-1" />
        <div className="flex flex-wrap items-center gap-2">
          <LibraryManagement model={libraryModel} />
          <button type="button" className="btn btn-secondary" onClick={() => setDialog("links")} aria-label="Shared links"><Icon name="link" size={16} /><span className="hidden md:inline">Links</span></button>
          <button type="button" className="btn btn-secondary" onClick={() => setDialog("settings")} aria-label="Gallery settings"><Icon name="sliders" size={16} /></button>
          <button type="button" className="btn btn-primary" onClick={() => setDialog("upload")}><Icon name="upload" size={16} /> Upload</button>
        </div>
      </header>

      {notice && (
        <div role="status" className="flex items-start gap-2">
          <div className="flex-1"><Notice tone={notice.tone}>{notice.text}</Notice></div>
          <button type="button" aria-label="Dismiss" onClick={() => setNotice(null)} className="mt-2 grid size-8 place-items-center rounded-full text-muted hover:bg-[var(--surface-2)]"><Icon name="close" size={15} /></button>
        </div>
      )}

      <div className="grid items-start gap-5 lg:grid-cols-[220px_minmax(0,1fr)]">
        <nav aria-label="Gallery" className="card flex gap-1 overflow-x-auto p-2! [scrollbar-width:none] lg:sticky lg:top-6 lg:flex-col lg:overflow-visible">
          {NAV.map((n) => {
            const active = section === n.id || (n.id === "albums" && section === "album");
            return (
              <a key={n.id} href={`#/gallery${n.id === "photos" ? "" : `/${n.id}`}`} aria-current={active ? "page" : undefined} className={`side-link flex-none ${active ? "active" : ""}`}>
                <Icon name={n.icon} size={17} /> {n.label}
              </a>
            );
          })}
          {libraryModel.libraries.length > 0 && <p className="hidden px-2.5 pt-3 pb-1 text-xs font-semibold text-muted lg:block">Libraries</p>}
          {libraryModel.libraries.map((l) => (
            <a key={l.id} href={`#/gallery/library/${l.id}`} aria-current={section === "library" && id === l.id ? "page" : undefined} className={`side-link flex-none ${section === "library" && id === l.id ? "active" : ""}`}>
              <Icon name="folder" size={17} /><span className="truncate">{l.name}</span>
              {l.pendingCount > 0 && <span className="ml-auto font-mono text-[10.5px] text-muted" title={`${l.pendingCount} waiting for previews`}>{l.pendingCount}</span>}
            </a>
          ))}
        </nav>

        <main className="min-w-0">
          {section === "album" && id && !scoped && (
            <AlbumHeader id={id} reloadKey={reloadKey} onBack={() => go("/albums")} onDeleted={() => go("/albums")} onChanged={reload}
              onShare={(a: Album) => { setShareTarget({ ids: [], albumId: a.id, title: a.name }); setDialog("share"); }} />
          )}
          {(showTimeline || section === "explore" || section === "map" || section === "albums" || section === "duplicates" || section === "hidden") && section !== "album" && (
            <div className="mb-4 flex flex-wrap items-center gap-3">
              {scoped && <button type="button" onClick={() => setScoped(null)} aria-label="Back" className="grid size-9 place-items-center rounded-full bg-surface ring-1 ring-line hover:bg-[var(--surface-2)]"><Icon name="arrowLeft" size={17} /></button>}
              {(showTimeline || scoped) && <h2 className="font-display text-2xl font-bold tracking-tight text-ink">{heading}</h2>}
              {showTimeline && total !== null && <span className="font-mono text-xs text-muted">{total.toLocaleString()} items</span>}
              {section === "trash" && <span className="text-xs text-muted">Items are deleted for good after the period set in Gallery settings.</span>}
            </div>
          )}

          {showTimeline && (
            <Timeline
              filters={filters}
              selected={selected}
              onSelection={(next) => setSelected(next)}
              onOpen={openViewer}
              header={timelineHeader}
              flat={section === "trash"}
              reloadKey={reloadKey}
              onTotal={setTotal}
              onItems={onItems}
              empty={<EmptyState icon={section === "trash" ? "trash" : "image"} illustration="noMedia" title={emptyTitle}
                action={section === "photos" && !query && !scoped ? <button type="button" className="btn btn-primary" onClick={() => setDialog("upload")}><Icon name="upload" size={16} /> Upload</button> : undefined}>{emptyBody}</EmptyState>}
            />
          )}
          {!scoped && section === "hidden" && !unlocked && <HiddenGate onUnlocked={() => setUnlocked(true)} />}
          {!scoped && section === "explore" && <ExploreView onFilter={(f, title) => setScoped({ filters: f, title })} />}
          {!scoped && section === "map" && (
            <Suspense fallback={<div className="skeleton h-[60vh] rounded-[28px]" />}>
              <MapView filters={{ view: "timeline" }} onArea={(bbox) => setScoped({ filters: { bbox }, title: "Photos in this area" })} onSettings={() => setDialog("settings")} />
            </Suspense>
          )}
          {!scoped && section === "albums" && <AlbumsView onOpen={(a) => go(`/album/${a}`)} onNew={(smart) => setDialog(smart ? "newSmart" : "newAlbum")} />}
          {!scoped && section === "duplicates" && <DuplicatesView onOpen={openViewer} />}
        </main>
      </div>

      {selected.size > 0 && (
        <div className="fixed inset-x-3 bottom-24 z-40 mx-auto flex max-w-fit flex-wrap items-center justify-center gap-1 rounded-[22px] bg-ink px-2 py-2 text-white shadow-2xl sm:bottom-6" role="toolbar" aria-label="Selected items">
          <button type="button" onClick={() => setSelected(new Set())} aria-label="Clear selection" className="grid size-9 place-items-center rounded-full hover:bg-white/12"><Icon name="close" size={17} /></button>
          <span className="px-2 text-[13.5px] font-semibold">{selected.size} selected</span>
          {section === "trash" ? (
            <>
              <BarButton icon="restore" label="Restore" onClick={() => void runBulk("restore", null, "Restored")} />
              <BarButton icon="trash" label="Delete for good" onClick={() => setConfirm({
                title: `Delete ${selected.size} item${selected.size === 1 ? "" : "s"} for good?`, body: "The files are removed from the server and cannot be brought back.", confirmLabel: "Delete for good", danger: true,
                run: async () => { await runBulk("purge", null, "Deleted"); },
              })} />
            </>
          ) : (
            <>
              <BarButton icon="heart" label="Favourite" onClick={() => void runBulk("favorite", !selItems.every((i) => i.favorite), selItems.every((i) => i.favorite) ? "Unfavourited" : "Favourited")} />
              <BarButton icon="album" label="Add to album" onClick={() => openDialog("album")} />
              <BarButton icon="share" label="Share link" onClick={() => { setShareTarget({ ids, title: `${ids.length} photos` }); setDialog("share"); }} />
              <BarButton icon="download" label="Download" onClick={download} />
              <BarButton icon="tag" label="Tag" onClick={() => openDialog("tag")} />
              <BarButton icon="mapPin" label="Location" onClick={() => openDialog("location")} />
              {selected.size === 2 && selItems.length === 2 && <BarButton icon="columns" label="Compare" onClick={() => setCompare([selItems[0]!, selItems[1]!])} />}
              {section === "album" && id && <BarButton icon="close" label="Remove from album" onClick={() => void runBulk("albumRemove", id, "Removed")} />}
              {section === "album" && id && selected.size === 1 && <BarButton icon="image" label="Use as cover" onClick={async () => { await api(`${G}/albums/${id}`, { method: "PUT", body: { coverItemId: ids[0] } }).then(() => { say("Album cover changed"); reload(); }, (e: unknown) => say(errorMessage(e), "error")); }} />}
              <BarButton icon="archive" label={section === "archive" ? "Unarchive" : "Archive"} onClick={() => void runBulk("archive", section !== "archive", section === "archive" ? "Unarchived" : "Archived")} />
              <BarButton icon="eyeoff" label={section === "hidden" ? "Unhide" : "Hide"} onClick={() => void runBulk("hide", section !== "hidden", section === "hidden" ? "Unhid" : "Hid")} />
              <BarButton icon="trash" label="Move to recycle bin" onClick={() => void runBulk("trash", null, "Moved to the recycle bin:")} />
            </>
          )}
        </div>
      )}

      <UploadPill onOpen={() => setDialog("upload")} />

      {viewer && (
        <Viewer
          items={viewer.items}
          index={viewer.index}
          onIndex={(index) => setViewer((v) => (v ? { ...v, index } : v))}
          onClose={closeViewer}
          onChanged={(item) => { setViewerDirty(true); setViewer((v) => (v ? { ...v, items: v.items.map((i) => (i.id === item.id ? item : i)) } : v)); }}
          onRemoved={(gone) => { setViewerDirty(true); setViewer((v) => (v ? { ...v, items: v.items.filter((i) => !gone.includes(i.id)) } : v)); }}
          onEdit={(item) => setEditing(item)}
          onShare={(list) => { setShareTarget({ ids: list, title: viewer.items.find((i) => i.id === list[0])?.name ?? "Photo" }); setDialog("share"); }}
          onAddToAlbum={(list) => openDialog("album", list)}
        />
      )}
      {editing && <Editor item={editing} onClose={() => setEditing(null)} onSaved={(msg) => { say(msg); setViewer(null); reload(); }} />}
      {compare && <Compare items={compare} onClose={() => setCompare(null)} />}

      <AlbumPicker ids={dialogIds} open={dialog === "album"} onClose={() => setDialog(null)} onDone={(m) => { say(m); setSelected(new Set()); }} />
      <TagDialog ids={dialogIds} open={dialog === "tag"} onClose={() => setDialog(null)} onDone={(m) => { say(m); setSelected(new Set()); reload(); }} />
      <LocationDialog ids={dialogIds} open={dialog === "location"} onClose={() => setDialog(null)} onDone={(m) => { say(m); setSelected(new Set()); reload(); }} />
      <ShareDialog ids={shareTarget.ids} albumId={shareTarget.albumId} title={shareTarget.title} open={dialog === "share"} onClose={() => setDialog(null)} />
      <LinksDialog open={dialog === "links"} onClose={() => setDialog(null)} />
      <SettingsDialog open={dialog === "settings"} onClose={() => setDialog(null)} />
      <UploadDialog open={dialog === "upload"} onClose={() => setDialog(null)} />
      <AlbumEditor smart={dialog === "newSmart"} open={dialog === "newAlbum" || dialog === "newSmart"} onClose={() => setDialog(null)} onSaved={(a) => go(`/album/${a}`)} />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

function BarButton({ icon, label, onClick }: { icon: IconName; label: string; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} title={label} aria-label={label} className="grid size-9 place-items-center rounded-full hover:bg-white/12 focus-visible:bg-white/12">
      <Icon name={icon} size={17} />
    </button>
  );
}

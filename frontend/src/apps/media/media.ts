import { useCallback, useEffect, useState } from "react";
import { api, errorMessage } from "../../lib/api";

export type MediaKind = "gallery" | "movies" | "music";

export interface MediaItem {
  id: number;
  name: string;
  mediaType: "image" | "video" | "audio";
  libraryName: string;
  modified: number;
  size: number;
  favorite: boolean;
  position: number;
  /** 0 waiting for the media engine, 1 ready, 2 problem. */
  state: 0 | 1 | 2;
  /** Thumbnail version; null until a preview exists. */
  thumb: number | null;
  addedAt: number | null;
  takenAt: number | null;
  dateSource: "exif" | "file" | null;
  width: number | null;
  height: number | null;
  duration: number | null;
  place: string | null;
  title: string | null;
  artist: string | null;
  albumArtist: string | null;
  album: string | null;
  trackNo: number | null;
  discNo: number | null;
  year: number | null;
  genre: string | null;
}

export interface Library {
  id: number;
  name: string;
  path: string;
  shared: boolean;
  manageable: boolean;
  lastScan: number | null;
  itemCount: number;
  pendingCount: number;
  failedCount: number;
}

interface ItemPage {
  items: MediaItem[];
  nextOffset: number | null;
}

export const mediaPath = (kind: MediaKind) => `/v1/media/${kind}`;
export const itemPath = (kind: MediaKind, id: number) => `${mediaPath(kind)}/items/${id}`;
export const itemFile = (kind: MediaKind, id: number, download = false) => `/api${itemPath(kind, id)}/file${download ? "?download=true" : ""}`;
/** Cached preview: "thumb" (360 px) for grids, "preview" (1440 px) for viewers. */
export const thumbUrl = (kind: MediaKind, item: Pick<MediaItem, "id" | "thumb">, size: "thumb" | "preview" = "thumb") =>
  item.thumb ? `/api${itemPath(kind, item.id)}/thumb?size=${size}&v=${item.thumb}` : null;
export const mediaTitle = (item: MediaItem) => item.title ?? item.name.replace(/\.[^.]+$/, "");
export const dateLabel = (time: number) => new Date(time * 1000).toLocaleDateString(undefined, { dateStyle: "medium" });

export function useLibrary(kind: MediaKind) {
  const [libraries, setLibraries] = useState<Library[]>([]);
  const [library, setLibrary] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<"all" | "favorites" | "progress">("all");
  const [page, setPage] = useState<ItemPage | null>(null);
  const [pageKey, setPageKey] = useState("");
  const [offset, setOffset] = useState(0);
  const [revision, setRevision] = useState(0);
  const [libraryError, setLibraryError] = useState<string | null>(null);
  const [pageError, setPageError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    api<Library[]>(`${mediaPath(kind)}/libraries`).then(
      (rows) => { if (active) { setLibraries(rows); setLibraryError(null); } },
      (err: unknown) => { if (active) setLibraryError(errorMessage(err)); },
    );
    return () => { active = false; };
  }, [kind, revision]);

  const params = new URLSearchParams({ q: query.trim(), offset: String(offset) });
  if (library !== null) params.set("library", String(library));
  if (filter === "favorites") params.set("favorite", "true");
  if (filter === "progress") params.set("in_progress", "true");
  const request = `${mediaPath(kind)}/items?${params}`;

  useEffect(() => {
    let active = true;
    setPageError(null);
    const timer = window.setTimeout(() => {
      api<ItemPage>(request).then(
        (result) => {
          if (active) { setPage(result); setPageKey(request); }
        },
        (err: unknown) => {
          if (active) { setPageError(errorMessage(err)); setPage(null); setPageKey(request); }
        },
      );
    }, 160);
    return () => { active = false; window.clearTimeout(timer); };
  }, [request, revision]);

  const changeLibrary = (id: number | null) => { setOffset(0); setLibrary(id); };
  const changeQuery = (value: string) => { setOffset(0); setQuery(value); };
  const changeFilter = (value: typeof filter) => { setOffset(0); setFilter(value); };
  const reload = useCallback(() => setRevision((v) => v + 1), []);
  const changeFavorite = async (item: MediaItem) => {
    setActionError(null);
    try {
      await api(itemPath(kind, item.id) + "/state", { method: "PUT", body: { favorite: !item.favorite } });
      reload();
      return !item.favorite;
    } catch (err) {
      setActionError(errorMessage(err));
      throw err;
    }
  };

  return {
    kind, libraries, library, changeLibrary, query, changeQuery, filter, changeFilter, offset, setOffset,
    page: pageKey === request ? page : null,
    error: actionError || libraryError || pageError, reload, changeFavorite,
  };
}

export type MediaLibrary = ReturnType<typeof useLibrary>;

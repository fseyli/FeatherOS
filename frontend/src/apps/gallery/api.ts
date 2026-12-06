import { api } from "../../lib/api";

export const G = "/v1/media/gallery";

export interface GItem {
  id: number;
  name: string;
  mediaType: "image" | "video";
  size: number;
  state: 0 | 1 | 2;
  thumb: number | null;
  takenAt: number | null;
  dateSource: "exif" | "file" | null;
  addedAt: number | null;
  width: number | null;
  height: number | null;
  duration: number | null;
  place: string | null;
  rating: number | null;
  favorite: boolean;
  archived: boolean;
  motion: boolean;
  liveVideoId: number | null;
  edited: boolean;
  trashedAt: number | null;
}

export type View = "timeline" | "favorites" | "archive" | "hidden" | "trash";

export interface Filters {
  view?: View;
  library?: number;
  album?: number;
  tag?: string;
  place?: string;
  country?: string;
  camera?: string;
  media?: "image" | "video" | "raw" | "screenshot" | "panorama" | "motion" | "live";
  year?: number;
  month?: number;
  from?: number;
  to?: number;
  rating?: number;
  q?: string;
  bbox?: string;
  sort?: "taken_desc" | "taken_asc" | "added_desc" | "name";
}

export interface Page {
  items: GItem[];
  nextOffset: number | null;
}

export interface Bucket {
  year: number;
  month: number;
  count: number;
}

export function query(f: Filters, extra: Record<string, string | number | undefined> = {}) {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries({ ...f, ...extra })) {
    if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  }
  const s = p.toString();
  return s ? `?${s}` : "";
}

export const browse = (f: Filters, offset = 0, limit = 200) => api<Page>(`${G}/browse${query(f, { offset, limit })}`);
export const timeline = (f: Filters) => api<Bucket[]>(`${G}/timeline${query({ ...f, month: undefined })}`);

export const thumbSrc = (item: Pick<GItem, "id" | "thumb">, size: "thumb" | "preview" = "thumb") =>
  item.thumb ? `/api${G}/items/${item.id}/thumb?size=${size}&v=${item.thumb}` : null;
export const originalSrc = (id: number, download = false) => `/api${G}/items/${id}/file${download ? "?download=true" : ""}`;

/** Capture times are the camera's wall clock stored as UTC, so format them in UTC. */
export function wallDate(secs: number | null, opts: Intl.DateTimeFormatOptions) {
  if (secs === null) return "";
  return new Date(secs * 1000).toLocaleString(undefined, { timeZone: "UTC", ...opts });
}

export const monthName = (m: number, style: "long" | "short" = "long") => new Date(Date.UTC(2000, m - 1, 1)).toLocaleString(undefined, { month: style, timeZone: "UTC" });

export interface Extra {
  rating: number | null;
  caption: string | null;
  edits: Recipe | null;
  motion: boolean;
  liveVideoId: number | null;
  manualDate: boolean;
  manualLocation: boolean;
  canEdit: boolean;
  favorite: boolean;
  archived: boolean;
  tags: string[];
  albums: { id: number; name: string }[];
}

export interface Info {
  id: number;
  name: string;
  relativePath: string;
  libraryName: string;
  mediaType: string;
  size: number;
  modified: number;
  takenAt: number | null;
  dateSource: string | null;
  width: number | null;
  height: number | null;
  duration: number | null;
  cameraMake: string | null;
  cameraModel: string | null;
  lens: string | null;
  iso: number | null;
  fNumber: number | null;
  exposure: string | null;
  focalLength: number | null;
  lat: number | null;
  lon: number | null;
  place: string | null;
  error: string | null;
  video: { videoCodec: string | null; audioCodec: string | null; hdr: boolean; container: string | null } | null;
}

export const info = (id: number) => api<Info>(`${G}/items/${id}/info`);
export const extra = (id: number) => api<Extra>(`${G}/items/${id}/extra`);

export type BulkAction =
  | "favorite" | "archive" | "hide" | "rating" | "tagAdd" | "tagRemove" | "albumAdd" | "albumRemove"
  | "trash" | "restore" | "purge" | "location" | "shiftDate";

export const bulk = (ids: number[], action: BulkAction, value?: unknown) =>
  api<{ done: number; skipped: number }>(`${G}/bulk`, { method: "POST", body: { ids, action, value: value ?? null } });

export interface Crop { x: number; y: number; w: number; h: number }

export interface Recipe {
  rotate: 0 | 90 | 180 | 270;
  straighten: number;
  flipH: boolean;
  flipV: boolean;
  crop: Crop | null;
  exposure: number;
  contrast: number;
  highlights: number;
  shadows: number;
  saturation: number;
  temperature: number;
  tint: number;
  grayscale: boolean;
}

export const EMPTY_RECIPE: Recipe = {
  rotate: 0, straighten: 0, flipH: false, flipV: false, crop: null,
  exposure: 0, contrast: 0, highlights: 0, shadows: 0, saturation: 0, temperature: 0, tint: 0, grayscale: false,
};

export interface Album {
  id: number;
  name: string;
  description: string;
  ownerId: number;
  ownerName: string;
  coverItemId: number | null;
  coverThumb: number | null;
  smart: boolean;
  sort: string;
  createdAt: number;
  updatedAt: number;
  role: "owner" | "contributor" | "viewer";
  memberCount: number;
  count: number;
  rules?: Rules | null;
  members?: { userId: number; username: string; role: "viewer" | "contributor" }[];
}

export interface Rule { field: string; value: string | number | boolean }
export interface Rules { match: "all" | "any"; rules: Rule[] }

export interface Group { label: string; count: number; coverId: number; coverThumb: number | null }

export interface Explore {
  places: Group[];
  countries: Group[];
  cameras: Group[];
  kinds: Record<string, number>;
  tags: { name: string; count: number }[];
}

export interface Memory {
  kind: "on_this_day" | "trip";
  title: string;
  subtitle: string;
  from: number;
  to: number;
  count: number;
  items: { id: number; thumb: number | null }[];
}

export interface GallerySettings {
  trashDays: number;
  mapProvider: "none" | "osm" | "custom";
  mapUrl: string;
  mapAttribution: string;
}

export interface ShareLink {
  id: number;
  title: string;
  albumId: number | null;
  itemCount: number;
  hasPassword: boolean;
  expiresAt: number | null;
  allowDownload: boolean;
  stripLocation: boolean;
  createdAt: number;
  revokedAt: number | null;
  views: number;
  lastViewedAt: number | null;
}

export function formatDuration(secs: number | null) {
  if (!secs) return "";
  const s = Math.round(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

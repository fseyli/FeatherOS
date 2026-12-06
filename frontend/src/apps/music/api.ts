import { api } from "../../lib/api";

export const M = "/v1/media/music";

export interface Track {
  id: number;
  name: string;
  title: string;
  artist: string;
  albumArtist: string;
  album: string;
  artistId: number | null;
  albumId: number | null;
  trackNo: number | null;
  discNo: number | null;
  year: number | null;
  genre: string | null;
  duration: number | null;
  thumb: number | null;
  favorite: boolean;
  rating: number | null;
  plays: number;
  size: number;
  bitrate: number | null;
  sampleRate: number | null;
  bitDepth: number | null;
  channels: number | null;
  trackGain: number | null;
  albumGain: number | null;
  addedAt: number | null;
  libraryId: number;
}

export interface Artist { id: number; name: string; albumCount: number; trackCount: number; coverId: number | null; coverThumb: number | null }

export interface Album {
  id: number;
  name: string;
  artist: string;
  artistId: number;
  year: number | null;
  genre: string | null;
  trackCount: number;
  duration: number;
  coverId: number | null;
  coverThumb: number | null;
  addedAt: number | null;
  plays: number;
}

export interface Genre { name: string; trackCount: number; albumCount: number }

export interface Playlist {
  id: number;
  ownerId: number;
  ownerName: string;
  name: string;
  description: string;
  smart: boolean;
  shared: boolean;
  createdAt: number;
  updatedAt: number;
  trackCount: number;
}

export interface Rule { field: string; value: string | number | boolean }
export interface Rules { match: "all" | "any"; rules: Rule[]; sort?: string; limit?: number }

export interface Station { id: number; name: string; streamUrl: string; homepage: string | null }

export interface Prefs { replayGain: "off" | "track" | "album"; crossfade: number }

export const cover = (id: number | null, thumb: number | null, size: "thumb" | "preview" = "thumb") =>
  id && thumb ? `/api${M}/items/${id}/thumb?size=${size}&v=${thumb}` : null;
export const trackCover = (t: Pick<Track, "id" | "thumb">, size: "thumb" | "preview" = "thumb") => cover(t.id, t.thumb, size);

const DIRECT = /\.(mp3|m4a|aac|flac|ogg|oga|opus|wav)$/i;
/** Original file when the browser can play it, otherwise a converted stream. */
export const trackSrc = (t: Pick<Track, "id" | "name">) => (DIRECT.test(t.name) ? `/api${M}/items/${t.id}/file` : `/api${M}/items/${t.id}/stream`);

export function time(secs: number | null | undefined) {
  if (!secs || !Number.isFinite(secs)) return "0:00";
  const s = Math.floor(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

export function longTime(secs: number) {
  if (secs < 60) return `${Math.round(secs)} s`;
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h ? `${h} h ${m} min` : `${m} min`;
}

export const favorite = (id: number, on: boolean) => api(`${M}/items/${id}/state`, { method: "PUT", body: { favorite: on } });
export const rate = (id: number, rating: number) => api(`${M}/tracks/${id}/rating`, { method: "PUT", body: { rating } });

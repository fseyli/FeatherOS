export const V = "/v1/media/movies";

export interface Card {
  id: number;
  kind: "movie" | "episode";
  title: string;
  year: number | null;
  genres: string;
  contentRating: string | null;
  duration: number | null;
  thumb: number | null;
  hasBackdrop: boolean;
  position: number;
  completed: boolean;
  favorite: boolean;
  showId: number | null;
  showTitle: string | null;
  season: number | null;
  episode: number | null;
  addedAt: number | null;
  plot: string | null;
  collection: string | null;
}

export interface ShowCard {
  id: number;
  title: string;
  year: number | null;
  genres: string;
  hasPoster: boolean;
  hasBackdrop: boolean;
  coverItem: number | null;
  coverThumb: number | null;
  episodes: number;
  watched: number;
  seasons: number;
  lastAdded: number | null;
}

export interface Track { index: number; codec: string | null; language: string | null; title: string | null; default: boolean; channels: number | null }
export interface Sub { key: string; label: string; language: string | null; embedded: boolean; bitmap: boolean; default?: boolean; index?: number }

export interface Details {
  item: Card;
  plot: string | null;
  tagline: string | null;
  director: string | null;
  cast: string[];
  studio: string | null;
  hasPoster: boolean;
  hasBackdrop: boolean;
  video: { container: string | null; videoCodec: string | null; audioCodec: string | null; hdr: boolean | null; width: number | null; height: number | null };
  audioTracks: Track[];
  subtitles: Sub[];
  chapters: { start: number; end: number; title: string | null }[];
  intro: { start: number; end: number } | null;
  creditsStart: number | null;
  trickplay: { version: number; interval: number; sprites: number; columns: number; rows: number; width: number } | null;
  playback: "direct" | "remux" | "transcode";
  next: Card | null;
  collectionItems: Card[];
}

export const poster = (c: Pick<Card, "id" | "thumb">, size: "thumb" | "preview" = "thumb") => (c.thumb ? `/api/v1/media/movies/items/${c.id}/thumb?size=${size}&v=${c.thumb}` : null);
export const backdrop = (id: number) => `/api${V}/details/${id}/art/backdrop`;
export const showArt = (id: number, kind: "poster" | "backdrop") => `/api${V}/shows/${id}/art/${kind}`;
export const genresOf = (c: { genres: string }) => {
  try {
    return JSON.parse(c.genres) as string[];
  } catch {
    return [];
  }
};

export function runtime(secs: number | null) {
  if (!secs) return "";
  const m = Math.round(secs / 60);
  return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`;
}

export function clock(secs: number) {
  if (!Number.isFinite(secs)) return "0:00";
  const s = Math.max(0, Math.floor(secs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${r}` : `${m}:${r}`;
}

export const episodeLabel = (c: Pick<Card, "season" | "episode">) => (c.season !== null && c.episode !== null ? `S${c.season} · E${c.episode}` : "");

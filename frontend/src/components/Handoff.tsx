import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { playTracks, seek, usePlayer } from "../apps/music/player";
import type { Track } from "../apps/music/api";
import { Icon } from "./icons";

interface Offer {
  from: string;
  kind: string;
  payload: { tracks?: Track[]; index?: number; position?: number };
}

/** Sends the current queue, at this second, to your other devices. */
export async function handOffMusic(): Promise<boolean> {
  const { queue, index, position } = usePlayer.getState();
  if (!queue.length) return false;
  await api("/handoff", { method: "PUT", body: { kind: "music", payload: { tracks: queue.slice(0, 200), index: Math.min(index, 199), position } } });
  return true;
}

/** "Continue <song> from <device>" when another device handed music off. */
export function HandoffBanner() {
  const [offer, setOffer] = useState<Offer | null>(null);
  useEffect(() => {
    const check = () => {
      if (document.visibilityState !== "visible") return;
      void api<Offer | null>("/handoff")
        .then((o) => setOffer(o && o.kind === "music" && o.payload.tracks?.length ? o : null))
        .catch(() => undefined);
    };
    check();
    const t = setInterval(check, 8000);
    return () => clearInterval(t);
  }, []);
  if (!offer?.payload.tracks) return null;
  const tracks = offer.payload.tracks;
  const index = Math.min(Math.max(offer.payload.index ?? 0, 0), tracks.length - 1);
  const take = () => void api("/handoff", { method: "DELETE" }).catch(() => undefined);
  return (
    <div className="fixed top-20 left-1/2 z-50 flex w-[min(520px,92vw)] -translate-x-1/2 items-center gap-3 rounded-[22px] bg-ink px-5 py-3.5 text-white shadow-2xl" role="status">
      <Icon name="music" size={20} />
      <div className="min-w-0 flex-1">
        <p className="text-[12.5px] text-white/65">Continue from {offer.from}</p>
        <p className="truncate text-[15px] font-semibold">{tracks[index]?.title || tracks[index]?.name}</p>
      </div>
      <button
        type="button"
        className="rounded-full bg-white px-4 py-1.5 text-[13px] font-semibold text-black"
        onClick={() => {
          playTracks(tracks, index);
          setTimeout(() => seek(offer.payload.position ?? 0), 900);
          take();
          setOffer(null);
        }}
      >
        Play here
      </button>
      <button
        type="button"
        className="text-[13px] text-white/65 hover:text-white"
        onClick={() => {
          take();
          setOffer(null);
        }}
      >
        Not now
      </button>
    </div>
  );
}

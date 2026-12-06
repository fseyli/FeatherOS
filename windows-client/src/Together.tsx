import { useEffect, useState } from "react";
import { continueMusic, featherApi, type MTrack } from "./Media";
import { callBackend, type ClientStatePayload } from "./lib/bridge";
import { Icon } from "./ui";

interface Clip {
  id: number;
  from: string;
  kind: "text" | "link" | "image";
  content: string;
}

/**
 * Background checks for the main window: a lost-device mark (then sign out),
 * and music another device handed off ("Continue <song> from <phone>").
 */
export function TogetherLayer({ onSignedOut }: { onSignedOut: (s: ClientStatePayload) => void }) {
  const [offer, setOffer] = useState<{ from: string; tracks: MTrack[]; index: number; position: number } | null>(null);
  useEffect(() => {
    const check = async () => {
      try {
        const st = await featherApi<{ lost: boolean }>("/device/status");
        if (st.lost) {
          await featherApi("/device/wiped", "POST").catch(() => undefined);
          onSignedOut(await callBackend<ClientStatePayload>("disconnect_server"));
          return;
        }
      } catch {
        // Offline or signed out: nothing to do.
      }
      if (document.visibilityState !== "visible") return;
      try {
        const h = await featherApi<{ from: string; kind: string; payload: { tracks?: MTrack[]; index?: number; position?: number } } | null>("/handoff");
        if (h && h.kind === "music" && h.payload.tracks?.length) {
          setOffer({ from: h.from, tracks: h.payload.tracks, index: Math.min(h.payload.index ?? 0, h.payload.tracks.length - 1), position: h.payload.position ?? 0 });
        } else setOffer(null);
      } catch {
        setOffer(null);
      }
    };
    void check();
    const t = setInterval(() => void check(), 10000);
    return () => clearInterval(t);
  }, [onSignedOut]);

  if (!offer) return null;
  const take = () => void featherApi("/handoff", "DELETE").catch(() => undefined);
  const t = offer.tracks[offer.index];
  return (
    <div className="fixed top-4 left-1/2 z-50 flex w-[min(460px,90vw)] -translate-x-1/2 items-center gap-3 rounded-[18px] bg-panel px-4 py-3 text-white shadow-2xl" role="status">
      <Icon name="music" size={18} />
      <div className="min-w-0 flex-1">
        <p className="text-[12px] text-white/65">Continue from {offer.from}</p>
        <p className="truncate text-[14px] font-semibold">{t?.title || t?.name}</p>
      </div>
      <button
        type="button"
        className="rounded-full bg-white px-3.5 py-1.5 text-[12.5px] font-semibold text-black"
        onClick={() => {
          continueMusic(offer.tracks, offer.index, offer.position);
          take();
          setOffer(null);
        }}
      >
        Play here
      </button>
      <button type="button" className="text-[12.5px] text-white/65" onClick={() => { take(); setOffer(null); }}>
        Not now
      </button>
    </div>
  );
}

/** Home card: what your other devices copied, and "send my clipboard". */
export function ClipboardCard() {
  const [state, setState] = useState<{ enabled: boolean; me: string; items: Clip[] } | null>(null);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    const load = () => void featherApi<{ enabled: boolean; me: string; items: Clip[] }>("/clipboard").then(setState).catch(() => setState(null));
    load();
    const t = setInterval(load, 6000);
    return () => clearInterval(t);
  }, []);
  if (!state?.enabled) return null;
  const latest = state.items.find((i) => i.from !== state.me && i.kind !== "image");
  const send = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (!text) return setNote("Your clipboard is empty.");
      await featherApi("/clipboard", "POST", { kind: /^https?:\/\/\S+$/.test(text.trim()) ? "link" : "text", content: text });
      setNote("Sent to your other devices.");
    } catch {
      setNote("Couldn't read the clipboard.");
    }
  };
  return (
    <section className="card">
      <div className="flex items-center gap-2">
        <Icon name="copy" size={17} />
        <h2 className="flex-1 text-[15px] font-semibold">Shared clipboard</h2>
        <button type="button" className="btn btn-sm" onClick={() => void send()}>Send what I copied</button>
      </div>
      {latest ? (
        <div className="mt-3 flex items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="text-[12px] text-muted">From {latest.from}</p>
            <p className="truncate text-[14px]">{latest.content}</p>
          </div>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => void navigator.clipboard.writeText(latest.content).then(() => setNote("Copied."))}>
            Copy
          </button>
        </div>
      ) : (
        <p className="mt-2 text-[13px] text-muted">Nothing from your other devices in the last 10 minutes.</p>
      )}
      {note && <p className="mt-2 text-[12.5px] text-muted">{note}</p>}
    </section>
  );
}

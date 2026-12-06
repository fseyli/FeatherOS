import { useRef, useState, type SyntheticEvent } from "react";
import { Icon } from "../../components/icons";
import { Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { itemFile, itemPath, type MediaItem, type MediaKind } from "./media";

export function MediaPlayer({ kind, item, onEnded, autoPlay = false }: {
  kind: MediaKind;
  item: MediaItem;
  onEnded?: () => void;
  autoPlay?: boolean;
}) {
  const [converted, setConverted] = useState(false);
  const [start, setStart] = useState(0);
  const [requestedStart, setRequestedStart] = useState(Math.floor(item.position));
  const [failed, setFailed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const lastSaved = useRef(item.position);
  const position = useRef(item.position);
  const saving = useRef(false);
  const pending = useRef<number | null>(null);
  const path = itemPath(kind, item.id);
  const src = converted ? `/api${path}/stream?start=${start}` : itemFile(kind, item.id);

  const save = async (value: number) => {
    pending.current = value;
    if (saving.current) return;
    saving.current = true;
    try {
      while (pending.current !== null) {
        const next = pending.current;
        pending.current = null;
        await api(path + "/state", { method: "PUT", body: { position: next } });
        lastSaved.current = next;
        setError(null);
      }
    } catch (err) { setError(errorMessage(err)); }
    finally { saving.current = false; }
  };
  const updatePosition = (event: SyntheticEvent<HTMLMediaElement>) => {
    const element = event.currentTarget;
    if (element.ended || element.seeking || element.paused) return;
    position.current = element.currentTime + start;
    if (Number.isFinite(position.current) && Math.abs(lastSaved.current - position.current) >= 10 && !saving.current) {
      void save(position.current);
    }
  };
  const props = {
    src, autoPlay, controls: true, preload: "metadata" as const,
    onError: () => setFailed(true),
    onTimeUpdate: updatePosition,
    onLoadedMetadata: (event: SyntheticEvent<HTMLMediaElement>) => {
      const element = event.currentTarget;
      if (!converted && position.current > 0 && position.current < element.duration) element.currentTime = position.current;
    },
    onPause: (event: SyntheticEvent<HTMLMediaElement>) => {
      const element = event.currentTarget;
      if (!element.ended && element.currentTime > 0) void save(element.currentTime + start);
    },
    onEnded: () => { void save(0); onEnded?.(); },
  };

  return (
    <div className="grid gap-2">
      {item.mediaType === "audio"
        ? <audio key={src} {...props} className="w-full" />
        : <video key={src} {...props} playsInline className="max-h-[60vh] w-full rounded-2xl bg-panel" />}
      {failed && <Notice tone="warn">{converted ? "The server could not play this file in compatibility mode." : "This browser could not play the original file."}</Notice>}
      {error && <Notice tone="error">Playback position could not be saved. {error}</Notice>}
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
        <span className="chip bg-subtle">{converted ? "Compatibility stream · FFmpeg" : "Original file"}</span>
        {converted ? (
          <form className="flex flex-wrap items-center gap-2" onSubmit={(event) => {
            event.preventDefault();
            setFailed(false);
            setStart(requestedStart);
          }}>
            <label>Start at <input type="number" min={0} max={604800} value={requestedStart} onChange={(event) => setRequestedStart(Math.max(0, Number(event.target.value)))} className="w-20 rounded-full border border-line px-2 py-1" /> seconds</label>
            <button type="submit" className="btn btn-secondary btn-sm" disabled={requestedStart === start}>Seek</button>
          </form>
        ) : (
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => {
            const offset = Math.floor(position.current);
            setRequestedStart(offset);
            setStart(offset);
            setFailed(false);
            setConverted(true);
          }}>Play compatible stream</button>
        )}
        <a href={itemFile(kind, item.id, true)} className="btn btn-secondary btn-sm"><Icon name="download" size={15} /> Original</a>
      </div>
    </div>
  );
}

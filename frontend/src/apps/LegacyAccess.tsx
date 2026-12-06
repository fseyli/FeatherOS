import { useState } from "react";
import { FeatherMark, Icon } from "../components/icons";
import { formatBytes } from "../lib/format";

interface Entry {
  name: string;
  path: string;
  dir: boolean;
  size?: number;
}

/** Public page for a trusted person: their code opens the shared folders, read-only. */
export function LegacyAccess() {
  const [code, setCode] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [error, setError] = useState<string | null>(null);

  const open = async (p: string) => {
    setError(null);
    const r = await fetch(`/api/legacy/browse?path=${encodeURIComponent(p)}`, { headers: { "X-Legacy-Code": code } });
    const body = (await r.json().catch(() => ({}))) as { entries?: Entry[]; error?: string };
    if (!r.ok) return setError(body.error ?? "That code doesn't open anything right now.");
    setPath(p);
    setEntries(body.entries ?? []);
  };
  const up = path ? path.split("/").slice(0, -1).join("/") : "";

  return (
    <main className="flex min-h-screen flex-col items-center gap-6 px-4 py-12">
      <span className="flex size-14 items-center justify-center rounded-[20px] bg-ink">
        <FeatherMark size={30} />
      </span>
      <div className="w-full max-w-[720px] rounded-[30px] border border-line bg-surface p-8">
        <h1 className="font-display text-[26px] font-extrabold">Shared with you</h1>
        <p className="mt-1 text-[14px] text-muted">
          Someone chose you to have read-only access to some of their files if something happened to them. Enter the code they gave you.
        </p>
        {path === null ? (
          <form
            className="mt-6 flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void open("");
            }}
          >
            <input className="min-w-0 flex-1 rounded-xl border border-line bg-subtle px-4 py-3 font-mono tracking-widest uppercase" placeholder="XXXX-XXXX-XXXX" value={code} onChange={(e) => setCode(e.target.value)} autoFocus />
            <button className="btn" type="submit" disabled={code.length < 12}>
              Open
            </button>
          </form>
        ) : (
          <div className="mt-6">
            <div className="mb-3 flex items-center gap-2 text-[14px]">
              {path !== "" && (
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => void open(up.split("/").length <= 1 ? "" : up)}>
                  <Icon name="arrowLeft" size={15} /> Back
                </button>
              )}
              <span className="font-semibold">{path || "Folders"}</span>
            </div>
            <ul className="divide-y divide-line">
              {entries.map((e) => (
                <li key={e.path} className="flex items-center gap-3 py-2.5 text-[14px]">
                  <Icon name={e.dir ? "folder" : "doc"} size={18} />
                  {e.dir ? (
                    <button type="button" className="flex-1 text-left font-medium" onClick={() => void open(e.path)}>
                      {e.name}
                    </button>
                  ) : (
                    <a className="flex-1 font-medium" href={`/api/legacy/download?path=${encodeURIComponent(e.path)}&code=${encodeURIComponent(code)}`}>
                      {e.name}
                    </a>
                  )}
                  {!e.dir && e.size !== undefined && <span className="text-muted">{formatBytes(e.size)}</span>}
                </li>
              ))}
            </ul>
          </div>
        )}
        {error && <p className="mt-4 rounded-xl bg-rose-soft px-3.5 py-2.5 text-[13px] text-rose">{error}</p>}
      </div>
    </main>
  );
}

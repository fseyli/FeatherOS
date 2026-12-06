import { useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { Switch } from "../../installer/InstallerShell";
import { api, errorMessage } from "../../lib/api";

interface ClipItem {
  id: number;
  from: string;
  kind: "text" | "link" | "image";
  content: string;
  createdAt: number;
}

/** Shared clipboard between your phone, PC and this browser (off by default). */
export function ClipboardCard() {
  const [enabled, setEnabled] = useState(false);
  const [items, setItems] = useState<ClipItem[]>([]);
  const [msg, setMsg] = useState<string | null>(null);
  const load = () =>
    void api<{ enabled: boolean; items: ClipItem[] }>("/clipboard")
      .then((r) => {
        setEnabled(r.enabled);
        setItems(r.items);
      })
      .catch(() => undefined);
  useEffect(() => {
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, []);

  const toggle = async (on: boolean) => {
    await api("/clipboard/settings", { method: "PUT", body: { enabled: on } });
    load();
  };
  const sendMine = async () => {
    setMsg(null);
    try {
      const text = await navigator.clipboard.readText();
      if (!text) return setMsg("Your clipboard is empty.");
      await api("/clipboard", { body: { kind: /^https?:\/\/\S+$/.test(text.trim()) ? "link" : "text", content: text } });
      setMsg("Sent to your other devices.");
      load();
    } catch (e) {
      setMsg(e instanceof DOMException ? "Allow clipboard access in your browser, then try again." : errorMessage(e));
    }
  };

  return (
    <section className="card">
      <div className="flex items-start gap-4">
        <span className="flex size-11 flex-none items-center justify-center rounded-[15px] bg-ink text-white">
          <Icon name="copy" size={20} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-3">
            <h2 className="text-[17px] font-semibold">Shared clipboard</h2>
            <Switch checked={enabled} onChange={(v: boolean) => void toggle(v)} label="Shared clipboard" />
          </div>
          <p className="mt-0.5 text-[13.5px] text-muted">
            Copy on one device, paste on another, through your own server (works away from home too). Items are deleted after 10 minutes.
          </p>
          {enabled && (
            <>
              <button type="button" className="btn btn-sm mt-3" onClick={() => void sendMine()}>
                Send what I copied
              </button>
              {msg && <p className="mt-2 text-[13px] text-muted">{msg}</p>}
              <ul className="mt-3 divide-y divide-line">
                {items.length === 0 && <li className="py-2 text-[13px] text-muted">Nothing shared in the last 10 minutes.</li>}
                {items.map((it) => (
                  <li key={it.id} className="flex items-center gap-3 py-2.5">
                    <span className="min-w-0 flex-1">
                      <span className="block text-[12px] text-muted">From {it.from}</span>
                      {it.kind === "image" ? (
                        <img src={`data:image/png;base64,${it.content}`} alt="Shared picture" className="mt-1 max-h-24 rounded-lg" />
                      ) : (
                        <span className="block truncate text-[14px]">{it.content}</span>
                      )}
                    </span>
                    {it.kind !== "image" && (
                      <button type="button" className="btn btn-secondary btn-sm" onClick={() => void navigator.clipboard.writeText(it.content)}>
                        Copy
                      </button>
                    )}
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      </div>
    </section>
  );
}

interface LegacyPlan {
  days: number;
  folders: string[];
  state: "off" | "armed" | "warned" | "released";
  warnedAt: number | null;
  releasedAt: number | null;
  graceDays: number;
  lastActiveAt: number;
  contacts: { id: number; name: string; createdAt: number; lastOpenedAt: number | null }[];
}

const day = (t: number) => new Date(t * 1000).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });

/** Settings → Legacy access. */
export function LegacyPanel() {
  const [plan, setPlan] = useState<LegacyPlan | null>(null);
  const [folders, setFolders] = useState<string[]>([]);
  const [name, setName] = useState("");
  const [newCode, setNewCode] = useState<{ name: string; code: string } | null>(null);
  const [dry, setDry] = useState<{ warnAt: number; releaseAt: number; contacts: string[]; folders: string[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const load = () => void api<LegacyPlan>("/legacy").then(setPlan).catch((e) => setError(errorMessage(e)));
  useEffect(() => {
    load();
    void api<{ entries: { path: string; kind: string }[] }>("/files/list?path=/")
      .then((l) => setFolders(l.entries.filter((e) => e.kind === "dir").map((e) => e.path)))
      .catch(() => undefined);
  }, []);

  const save = async (next: Partial<{ enabled: boolean; days: number; folders: string[] }>) => {
    if (!plan) return;
    setError(null);
    try {
      setPlan(
        await api<LegacyPlan>("/legacy", {
          method: "PUT",
          body: { enabled: next.enabled ?? plan.state !== "off", days: next.days ?? plan.days, folders: next.folders ?? plan.folders },
        }),
      );
      setDry(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const addContact = async () => {
    setError(null);
    try {
      const r = await api<{ name: string; code: string }>("/legacy/contacts", { body: { name } });
      setNewCode(r);
      setName("");
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (!plan) return error ? <p className="text-rose">{error}</p> : null;
  const on = plan.state !== "off";
  return (
    <section className="card">
      <div className="flex items-start gap-4">
        <span className="flex size-11 flex-none items-center justify-center rounded-[15px] bg-ink text-white">
          <Icon name="heart" size={20} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-3">
            <h2 className="text-[17px] font-semibold">Legacy access</h2>
            <Switch checked={on} onChange={(v: boolean) => void save({ enabled: v })} label="Legacy access" />
          </div>
          <p className="mt-0.5 text-[13.5px] text-muted">
            If you stop signing in for a long time, the people you choose get read-only access to the folders you choose. You're warned first and have {plan.graceDays} days to say you're fine.
          </p>
        </div>
      </div>

      {plan.state === "warned" && (
        <div className="mt-4 flex items-center justify-between gap-3 rounded-[16px] bg-amber-soft px-4 py-3 text-amber-ink">
          <span className="text-[14px] font-semibold">Legacy access starts on {day((plan.warnedAt ?? 0) + plan.graceDays * 86400)} unless you cancel.</span>
          <button type="button" className="btn btn-sm" onClick={() => void api<LegacyPlan>("/legacy/fine", { method: "POST" }).then(setPlan)}>
            I'm fine
          </button>
        </div>
      )}
      {plan.state === "released" && (
        <div className="mt-4 flex items-center justify-between gap-3 rounded-[16px] bg-rose-soft px-4 py-3 text-rose">
          <span className="text-[14px] font-semibold">Legacy access is open since {day(plan.releasedAt ?? 0)}.</span>
          <button type="button" className="btn btn-sm" onClick={() => void api<LegacyPlan>("/legacy/fine", { method: "POST" }).then(setPlan)}>
            Close it again
          </button>
        </div>
      )}

      <div className="mt-5 grid gap-5 md:grid-cols-2">
        <div>
          <p className="mb-2 text-[13px] font-semibold">Wait this long without a sign-in</p>
          <select className="w-full rounded-xl border border-line bg-surface px-3 py-2" value={plan.days} onChange={(e) => void save({ days: Number(e.target.value) })}>
            {[30, 60, 90, 180, 365].map((d) => (
              <option key={d} value={d}>{d >= 365 ? "1 year" : `${d} days`}</option>
            ))}
          </select>
          <p className="mt-4 mb-2 text-[13px] font-semibold">Folders they can open (read-only)</p>
          <div className="flex flex-col gap-1.5">
            {folders.length === 0 && <span className="text-[13px] text-muted">No folders yet.</span>}
            {folders.map((f) => (
              <label key={f} className="flex items-center gap-2 text-[14px]">
                <input
                  type="checkbox"
                  checked={plan.folders.includes(f)}
                  onChange={(e) => void save({ folders: e.target.checked ? [...plan.folders, f] : plan.folders.filter((x) => x !== f) })}
                />
                {f}
              </label>
            ))}
          </div>
        </div>
        <div>
          <p className="mb-2 text-[13px] font-semibold">Trusted people</p>
          <ul className="divide-y divide-line">
            {plan.contacts.map((c) => (
              <li key={c.id} className="flex items-center justify-between py-2 text-[14px]">
                <span>
                  {c.name}
                  {c.lastOpenedAt && <span className="text-[12px] text-muted"> · opened {day(c.lastOpenedAt)}</span>}
                </span>
                <button type="button" className="text-[12.5px] text-rose" onClick={() => void api(`/legacy/contacts/${c.id}`, { method: "DELETE" }).then(load)}>
                  Remove
                </button>
              </li>
            ))}
          </ul>
          <div className="mt-2 flex gap-2">
            <input className="min-w-0 flex-1 rounded-xl border border-line bg-surface px-3 py-2 text-[14px]" placeholder="Name, e.g. Sam" value={name} onChange={(e) => setName(e.target.value)} />
            <button type="button" className="btn btn-sm" disabled={!name.trim()} onClick={() => void addContact()}>
              Add
            </button>
          </div>
          {newCode && (
            <div className="mt-3 rounded-[16px] bg-amber-soft px-4 py-3 text-amber-ink">
              <p className="text-[13.5px] font-semibold">Give this to {newCode.name} now (shown once)</p>
              <p className="mt-1 font-mono text-[18px] tracking-widest">{newCode.code}</p>
              <p className="mt-1 text-[12.5px]">
                Tell them: "If something happens to me, go to {location.origin}/#/legacy and enter this code." Until then it opens nothing.
              </p>
            </div>
          )}
        </div>
      </div>

      <div className="mt-5 flex flex-wrap items-center gap-3">
        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void api<typeof dry>("/legacy/dry-run").then(setDry)}>
          Try a dry run
        </button>
        {dry && (
          <p className="text-[13.5px] text-body">
            If you stopped signing in today: you'd be warned on <b>{day(dry.warnAt)}</b>; on <b>{day(dry.releaseAt)}</b>{" "}
            {dry.contacts.length ? dry.contacts.join(", ") : "nobody yet"} could open {dry.folders.length ? dry.folders.join(", ") : "no folders yet"}.
          </p>
        )}
      </div>
      {error && <p className="mt-3 text-[13px] text-rose">{error}</p>}
    </section>
  );
}

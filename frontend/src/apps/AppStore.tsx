import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { Icon } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { RunDialog, type RunRequest } from "../components/RunDialog";
import { AppIcon, EmptyState, Modal, Notice } from "../components/ui";
import { api, ApiError, errorMessage } from "../lib/api";
import { navigate } from "../lib/router";
import { appUrl } from "../lib/socket";
import type { FormField, Stack, StoreApp, StoreAppDetail, StoreSource, Validation } from "../lib/types";
import { useAuth } from "../store/auth";
import { stackWebPort, useStacks } from "../store/stacks";

const OFFICIAL_CATALOGS = [
  {
    name: "CasaOS App Store",
    url: "https://github.com/IceWhaleTech/CasaOS-AppStore/archive/refs/heads/main.zip",
    note: "The catalog used by CasaOS and ZimaOS",
  },
  {
    name: "Runtipi App Store",
    url: "https://github.com/runtipi/runtipi-appstore/archive/refs/heads/master.zip",
    note: "Hundreds of community apps from Runtipi",
  },
];

const FEATURED_PICKS = ["immich", "jellyfin", "adguard", "nextcloud", "homeassistant", "vaultwarden", "paperless", "uptimekuma", "audiobookshelf", "syncthing"];

/** Popular apps, one at a time; changes every few seconds. Click anywhere to open the app. */
function FeaturedBanner({ apps, onOpen, isAdmin }: { apps: StoreApp[]; onOpen: (a: StoreApp) => void; isAdmin: boolean }) {
  const [i, setI] = useState(0);
  const [paused, setPaused] = useState(false);
  const reduce = useReducedMotion();
  useEffect(() => {
    if (paused || reduce || apps.length < 2) return;
    const id = window.setInterval(() => setI((n) => (n + 1) % apps.length), 5000);
    return () => window.clearInterval(id);
  }, [paused, reduce, apps.length]);
  const app = apps[i % apps.length];
  if (!app) return null;
  return (
    <section
      className="relative mb-5 animate-enter cursor-pointer overflow-hidden rounded-[28px] bg-panel text-white [animation-delay:.1s]"
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onClick={() => onOpen(app)}
      aria-roledescription="carousel"
      aria-label="Popular apps"
    >
      {/* Soft glow from the current app's icon. */}
      <AnimatePresence>
        <motion.div
          key={`glow-${app.appId}`}
          initial={{ opacity: 0 }}
          animate={{ opacity: 0.55 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.8 }}
          className="pointer-events-none absolute -top-24 right-[-10%] size-[420px] rounded-full blur-[90px]"
          style={{ backgroundImage: app.icon ? `url(${app.icon})` : undefined, backgroundSize: "cover", backgroundColor: app.icon ? undefined : "#444" }}
        />
      </AnimatePresence>
      <div className="relative flex min-h-[250px] flex-wrap items-center justify-between gap-8 p-7 pb-14 sm:p-9 sm:pb-14">
        <AnimatePresence mode="wait">
          <motion.div
            key={app.appId}
            initial={{ opacity: 0, x: reduce ? 0 : 24 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: reduce ? 0 : -24 }}
            transition={{ duration: 0.45, ease: [0.22, 1, 0.36, 1] }}
            className="max-w-xl min-w-0"
          >
            <span className="chip bg-panel-2 text-on-panel-muted">Popular · {app.category}</span>
            <h2 className="mt-4 text-[32px] leading-tight font-semibold tracking-[-0.02em]">{app.title}</h2>
            <p className="mt-2 line-clamp-2 text-[15px] leading-relaxed text-on-panel-muted">{app.tagline || "Available from " + app.sourceName}</p>
            <div className="mt-6 flex flex-wrap gap-2.5">
              <button type="button" className="btn bg-white! text-ink!" onClick={(e) => { e.stopPropagation(); onOpen(app); }}>
                <Icon name="download" size={17} /> {isAdmin ? `Install ${app.title}` : "See details"}
              </button>
              <button type="button" className="btn border border-white/25 bg-transparent! text-white! shadow-none!" onClick={(e) => { e.stopPropagation(); onOpen(app); }}>
                Details
              </button>
            </div>
          </motion.div>
        </AnimatePresence>
        <AnimatePresence mode="wait">
          <motion.span
            key={app.appId}
            initial={{ opacity: 0, scale: reduce ? 1 : 0.8, rotate: reduce ? 0 : -8 }}
            animate={{ opacity: 1, scale: 1, rotate: 0 }}
            exit={{ opacity: 0, scale: reduce ? 1 : 0.9 }}
            transition={{ duration: 0.55, ease: [0.22, 1, 0.36, 1] }}
            className="mr-2 hidden rounded-[34px] bg-panel-2 p-3 shadow-[0_30px_60px_-20px_rgb(0_0_0/0.6)] md:block"
            aria-hidden="true"
          >
            <AppIcon src={app.icon} name={app.title} size={132} radius={28} />
          </motion.span>
        </AnimatePresence>
      </div>
      {apps.length > 1 && (
        <div className="absolute bottom-5 left-7 flex items-center gap-1.5 sm:left-9" onClick={(e) => e.stopPropagation()}>
          {apps.map((a, n) => (
            <button
              key={a.appId}
              type="button"
              aria-label={`Show ${a.title}`}
              aria-current={n === i % apps.length}
              onClick={() => setI(n)}
              className="relative h-1.5 overflow-hidden rounded-full bg-white/25 transition-all duration-300"
              style={{ width: n === i % apps.length ? 28 : 8 }}
            >
              {n === i % apps.length && !paused && !reduce && (
                <motion.span key={i} className="absolute inset-y-0 left-0 bg-white" initial={{ width: "0%" }} animate={{ width: "100%" }} transition={{ duration: 5, ease: "linear" }} />
              )}
              {n === i % apps.length && (paused || reduce) && <span className="absolute inset-0 bg-white" />}
            </button>
          ))}
        </div>
      )}
    </section>
  );
}

/** The catalog's description, with "Show more" for long ones. */
function About({ text }: { text: string }) {
  const [more, setMore] = useState(false);
  const clean = text.replace(/[#*_`>]/g, "").replace(/\n{3,}/g, "\n\n").trim();
  const long = clean.length > 420;
  return (
    <div>
      <div className="mb-1.5 text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">About</div>
      <p className={`text-[14px] leading-relaxed whitespace-pre-line text-body ${long && !more ? "line-clamp-5" : ""}`}>{clean}</p>
      {long && (
        <button type="button" className="mt-1 text-[13px] font-semibold text-ink underline-offset-2 hover:underline" onClick={() => setMore((m) => !m)}>
          {more ? "Show less" : "Show more"}
        </button>
      )}
    </div>
  );
}

/** Screenshots in a scrolling strip; click one to see it large. */
function Screenshots({ urls, title }: { urls: string[]; title: string }) {
  const [open, setOpen] = useState<number | null>(null);
  const [broken, setBroken] = useState<Set<string>>(new Set());
  const shown = urls.filter((u) => !broken.has(u));
  if (shown.length === 0) return null;
  return (
    <div>
      <div className="mb-2 text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">Screenshots</div>
      <div className="-mx-1 flex snap-x gap-3 overflow-x-auto px-1 pb-2 no-scrollbar">
        {shown.map((u, n) => (
          <button key={u} type="button" onClick={() => setOpen(n)} className="flex-none snap-start overflow-hidden rounded-[16px] bg-subtle ring-1 ring-line transition-transform hover:-translate-y-0.5" aria-label={`${title} screenshot ${n + 1}`}>
            <img src={u} alt="" loading="lazy" referrerPolicy="no-referrer" className="h-[190px] w-auto max-w-[340px] object-cover" onError={() => setBroken((b) => new Set(b).add(u))} />
          </button>
        ))}
      </div>
      <AnimatePresence>
        {open !== null && shown[open] && (
          <motion.div
            className="fixed inset-0 z-[90] flex items-center justify-center bg-black/85 p-6"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            onClick={() => setOpen(null)}
            role="dialog"
            aria-label={`${title} screenshots`}
          >
            <img src={shown[open]} alt="" referrerPolicy="no-referrer" className="max-h-full max-w-full rounded-[16px] object-contain" onClick={(e) => e.stopPropagation()} />
            {shown.length > 1 && (
              <>
                <button type="button" aria-label="Previous" className="absolute left-5 flex size-11 items-center justify-center rounded-full bg-white/15 text-white hover:bg-white/30" onClick={(e) => { e.stopPropagation(); setOpen((open - 1 + shown.length) % shown.length); }}>
                  <Icon name="chevronLeft" size={22} />
                </button>
                <button type="button" aria-label="Next" className="absolute right-5 flex size-11 items-center justify-center rounded-full bg-white/15 text-white hover:bg-white/30" onClick={(e) => { e.stopPropagation(); setOpen((open + 1) % shown.length); }}>
                  <Icon name="chevronRight" size={22} />
                </button>
              </>
            )}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

function timeAgo(seconds: number | null): string {
  if (!seconds) return "never";
  const diff = Date.now() / 1000 - seconds;
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.round(diff / 60)} min ago`;
  if (diff < 86400) return `${Math.round(diff / 3600)} h ago`;
  return `${Math.round(diff / 86400)} days ago`;
}

function installedStack(stacks: Stack[], app: StoreApp): Stack | undefined {
  return stacks.find((s) => s.app.source === String(app.source) && s.app.appId === app.appId);
}

// ---------------------------------------------------------------------------
// Catalogs
// ---------------------------------------------------------------------------

function CatalogsModal({ open, onClose, onChanged }: { open: boolean; onClose: () => void; onChanged: () => void }) {
  const [sources, setSources] = useState<StoreSource[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");

  const load = useCallback(() => api<StoreSource[]>("/store/sources").then(setSources).catch(() => undefined), []);
  useEffect(() => {
    if (open) void load();
  }, [open, load]);

  const act = async (key: string, fn: () => Promise<unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await fn();
      await load();
      onChanged();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  };

  const add = (n: string, u: string) =>
    act(`add:${u}`, async () => {
      await api("/store/sources", { body: { name: n, url: u } });
      setName("");
      setUrl("");
    });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void add(name.trim(), url.trim());
  };

  const missing = OFFICIAL_CATALOGS.filter((c) => !sources.some((s) => s.url === c.url));

  return (
    <Modal open={open} onClose={onClose} title="Catalogs" subtitle="Where the App Store finds apps" width={680}>
      <div className="flex flex-col gap-5">
        {error && <Notice tone="error">{error}</Notice>}
        {busy?.startsWith("add:") && (
          <Notice tone="info">
            <span className="inline-flex items-center gap-2">
              <span className="live-dot" /> Downloading and indexing the catalog. This can take a minute.
            </span>
          </Notice>
        )}

        {sources.length > 0 && (
          <ul className="flex flex-col gap-2.5">
            {sources.map((s) => (
              <li key={s.id} className="flex flex-wrap items-center gap-3 rounded-2xl border border-line-soft bg-subtle p-3.5">
                <span className="flex size-10 flex-none items-center justify-center rounded-xl bg-surface text-teal">
                  <Icon name="layers" size={20} />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2 text-sm font-semibold">
                    {s.name}
                    {s.format && <span className="chip bg-slate-soft text-body capitalize">{s.format}</span>}
                  </div>
                  <div className="truncate text-xs text-muted" title={s.url}>
                    {s.appCount} apps · synced {timeAgo(s.lastSyncedAt)}
                  </div>
                  {s.lastError && <div className="mt-1 text-xs text-rose">{s.lastError}</div>}
                </div>
                <div className="flex gap-1.5">
                  <button type="button" className="btn btn-secondary btn-sm" disabled={busy !== null} onClick={() => void act(`sync:${s.id}`, () => api(`/store/sources/${s.id}/sync`, { method: "POST" }))}>
                    {busy === `sync:${s.id}` ? "Syncing…" : "Sync"}
                  </button>
                  <button
                    type="button"
                    className="icon-btn size-9! text-rose hover:bg-rose-soft!"
                    aria-label={`Remove ${s.name}`}
                    disabled={busy !== null}
                    onClick={() => void act(`rm:${s.id}`, () => api(`/store/sources/${s.id}`, { method: "DELETE" }))}
                  >
                    <Icon name="trash" size={18} />
                  </button>
                </div>
              </li>
            ))}
          </ul>
        )}

        {missing.length > 0 && (
          <div>
            <h3 className="mb-2 text-[13px] font-semibold text-body">Popular catalogs</h3>
            <div className="grid gap-2.5 sm:grid-cols-2">
              {missing.map((c) => (
                <button
                  key={c.url}
                  type="button"
                  disabled={busy !== null}
                  onClick={() => void add(c.name, c.url)}
                  className="flex items-center gap-3 rounded-2xl border border-line p-3.5 text-left transition-colors hover:bg-subtle disabled:opacity-60"
                >
                  <span className="flex size-9 flex-none items-center justify-center rounded-xl bg-teal-soft text-teal">
                    <Icon name="plus" size={18} />
                  </span>
                  <span className="min-w-0">
                    <span className="block text-sm font-semibold">{c.name}</span>
                    <span className="block text-xs text-muted">{c.note}</span>
                  </span>
                </button>
              ))}
            </div>
          </div>
        )}

        <form onSubmit={submit} className="flex flex-col gap-3 rounded-2xl border border-line-soft p-4">
          <h3 className="text-[13px] font-semibold text-body">Add another catalog</h3>
          <div className="grid gap-3 sm:grid-cols-[1fr_2fr]">
            <label className="field">
              Name
              <input required maxLength={80} value={name} onChange={(e) => setName(e.target.value)} placeholder="My apps" />
            </label>
            <label className="field">
              Zip URL or folder on the server
              <input required value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://github.com/…/archive/refs/heads/main.zip" />
            </label>
          </div>
          <p className="text-xs text-muted">CasaOS (Apps/&lt;app&gt;/docker-compose.yml) and Runtipi (apps/&lt;id&gt;/config.json) layouts are detected automatically.</p>
          <div>
            <button type="submit" className="btn btn-sm" disabled={busy !== null}>
              Add catalog
            </button>
          </div>
        </form>
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------

function FieldInput({ field, value, onChange }: { field: FormField; value: string; onChange: (v: string) => void }) {
  const label = `${field.label}${field.required && field.kind !== "random" ? "" : " (optional)"}`;
  if (field.kind === "boolean") {
    return (
      <label className="field">
        {label}
        <select value={value || "false"} onChange={(e) => onChange(e.target.value)} className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px]">
          <option value="true">Yes</option>
          <option value="false">No</option>
        </select>
      </label>
    );
  }
  const type = { password: "password", email: "email", number: "number", url: "url" }[field.kind] ?? "text";
  return (
    <label className="field">
      {label}
      <input
        type={type}
        value={value}
        required={field.required && field.kind !== "random"}
        minLength={field.kind !== "number" ? field.min : undefined}
        maxLength={field.kind !== "number" ? field.max : undefined}
        placeholder={field.kind === "random" ? "Leave empty to generate a secure value" : field.hint ?? ""}
        autoComplete={field.kind === "password" ? "new-password" : "off"}
        onChange={(e) => onChange(e.target.value)}
      />
      {field.hint && field.kind !== "random" && <span className="text-xs font-normal text-muted">{field.hint}</span>}
    </label>
  );
}

function InstallModal({
  app,
  onClose,
  onInstalled,
}: {
  app: StoreApp | null;
  onClose: () => void;
  onInstalled: (stack: string, title: string) => void;
}) {
  const [detail, setDetail] = useState<StoreAppDetail | null>(null);
  const [name, setName] = useState("");
  const [port, setPort] = useState("");
  const [values, setValues] = useState<Record<string, string>>({});
  const [showCompose, setShowCompose] = useState(false);
  const [permSheet, setPermSheet] = useState<{ riskLevel: string; permissions: { label: string; risk: string; detail: string }[] } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isAdmin = useAuth((s) => s.user?.role === "admin");

  useEffect(() => {
    setDetail(null);
    setPermSheet(null);
    setError(null);
    setShowCompose(false);
    if (!app) return;
    api<StoreAppDetail>(`/store/apps/${app.source}/${encodeURIComponent(app.appId)}`)
      .then((d) => {
        setDetail(d);
        setName(d.suggestedName);
        setPort(d.port ? String(d.port) : "");
        setValues(Object.fromEntries(d.formFields.map((f) => [f.env, f.default ?? ""])));
        void api<{ permissions: { riskLevel: string; permissions: { label: string; risk: string; detail: string }[] } }>(
          "/stacks/preview-permissions",
          { method: "POST", body: { compose: d.compose } },
        )
          .then((r) => setPermSheet(r.permissions))
          .catch(() => {});
      })
      .catch((err: unknown) => setError(errorMessage(err)));
  }, [app]);

  const install = async (e: FormEvent) => {
    e.preventDefault();
    if (!detail) return;
    setBusy(true);
    setError(null);
    try {
      const env = Object.fromEntries(Object.entries(values).filter(([, v]) => v.trim() !== ""));
      const res = await api<{ stack: string }>("/store/install", {
        body: {
          source: detail.source,
          appId: detail.appId,
          name: name.trim(),
          env,
          port: detail.format === "runtipi" && port ? Number(port) : undefined,
        },
      });
      onInstalled(res.stack, detail.title);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const removeTemplate = async () => {
    if (!detail) return;
    await api(`/store/templates/${encodeURIComponent(detail.appId)}`, { method: "DELETE" });
    onClose();
  };

  return (
    <Modal
      open={app !== null}
      onClose={onClose}
      width={760}
      title={
        <span className="flex items-center gap-4">
          <AppIcon src={app?.icon} name={app?.title ?? "?"} size={64} radius={20} />
          <span className="min-w-0">
            <span className="block text-[22px] leading-tight font-semibold tracking-[-0.02em]">{app?.title}</span>
            <span className="mt-1 flex flex-wrap items-center gap-1.5 text-[13px] font-normal text-muted">
              <span className="chip bg-subtle text-body">{app?.category}</span>
              <span>{app?.sourceName}</span>
              {detail?.author && <span>· by {detail.author}</span>}
            </span>
          </span>
        </span>
      }
      footer={
        isAdmin && detail ? (
          <>
            {detail.source === 0 && (
              <button type="button" className="btn btn-secondary mr-auto text-rose" onClick={() => void removeTemplate()}>
                Remove template
              </button>
            )}
            <button type="button" className="btn btn-secondary" onClick={onClose}>
              Cancel
            </button>
            <button type="submit" form="install-form" className="btn" disabled={busy} aria-busy={busy}>
              {busy ? "Preparing…" : "Install"}
            </button>
          </>
        ) : (
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Close
          </button>
        )
      }
    >
      {!detail && !error && <div className="h-40 animate-pulse rounded-2xl bg-subtle" />}
      {error && !detail && <Notice tone="error">{error}</Notice>}
      {detail && (
        <form id="install-form" onSubmit={install} className="flex flex-col gap-5">
          {detail.tagline && <p className="text-[17px] leading-snug font-medium text-ink">{detail.tagline}</p>}
          <Screenshots urls={detail.screenshots ?? []} title={detail.title} />
          {detail.description && detail.description !== detail.tagline && <About text={detail.description} />}
          <dl className="grid grid-cols-2 gap-2.5 text-[13px] sm:grid-cols-4">
            {[
              ["Developer", detail.author ?? "—"],
              ["Version", detail.version ?? "latest"],
              ["Web port", detail.port ? String(detail.port) : "—"],
              ["Platforms", detail.architectures.length ? detail.architectures.join(", ") : "any"],
            ].map(([k, v]) => (
              <div key={k} className="rounded-xl bg-subtle px-3 py-2">
                <dt className="text-xs text-muted">{k}</dt>
                <dd className="truncate font-semibold" title={v}>
                  {v}
                </dd>
              </div>
            ))}
          </dl>

          {permSheet && (
            <div className="rounded-2xl border border-line-soft bg-subtle/70 p-3.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-semibold tracking-wide text-muted uppercase">App permissions preview</span>
                <span
                  className={`chip uppercase ${
                    permSheet.riskLevel === "high"
                      ? "bg-rose-soft text-rose"
                      : permSheet.riskLevel === "medium"
                        ? "bg-amber-soft text-amber-ink"
                        : "bg-green-soft text-green-ink"
                  }`}
                >
                  {permSheet.riskLevel} risk
                </span>
              </div>
              {permSheet.permissions.length === 0 ? (
                <p className="mt-1.5 text-xs text-body">Isolated container networking and /DATA storage only — no elevated host permissions.</p>
              ) : (
                <ul className="mt-2 flex flex-col gap-1.5 text-xs text-body">
                  {permSheet.permissions.map((p, i) => (
                    <li key={i} className="flex items-start gap-2">
                      <span className={`chip h-5! px-1.5! text-[10px]! uppercase ${p.risk === "high" ? "bg-rose-soft text-rose" : "bg-amber-soft text-amber-ink"}`}>
                        {p.risk}
                      </span>
                      <span>
                        <strong className="text-ink">{p.label}:</strong> {p.detail}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}

          {error && <Notice tone="error">{error}</Notice>}

          {isAdmin ? (
            <div className="grid gap-4 sm:grid-cols-2">
              <label className="field">
                App name
                <input required pattern="[a-z0-9][a-z0-9_\-]{0,62}" value={name} onChange={(e) => setName(e.target.value.toLowerCase())} />
                <span className="text-xs font-normal text-muted">Data goes to /DATA/AppData/{name || "…"}</span>
              </label>
              {detail.format === "runtipi" && (
                <label className="field">
                  Web port
                  <input type="number" min={1} max={65535} required value={port} onChange={(e) => setPort(e.target.value)} />
                </label>
              )}
              {detail.formFields.map((field) => (
                <FieldInput key={field.env} field={field} value={values[field.env] ?? ""} onChange={(v) => setValues((prev) => ({ ...prev, [field.env]: v }))} />
              ))}
            </div>
          ) : (
            <Notice>Only administrators can install apps.</Notice>
          )}

          <div>
            <button type="button" className="inline-flex items-center gap-1.5 text-[13px] font-semibold text-ink" onClick={() => setShowCompose((s) => !s)}>
              <Icon name="code" size={16} />
              {showCompose ? "Hide" : "View"} compose file
            </button>
            {showCompose && (
              <pre className="mt-2 max-h-72 overflow-auto rounded-2xl bg-subtle p-4 font-mono text-[12px] leading-relaxed">{detail.compose}</pre>
            )}
          </div>
        </form>
      )}
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Custom app
// ---------------------------------------------------------------------------

const COMPOSE_STARTER = `services:
  app:
    image: nginx:alpine
    restart: unless-stopped
    ports:
      - "8090:80"
    volumes:
      - /DATA/AppData/$AppID/html:/usr/share/nginx/html
    environment:
      TZ: $TZ
`;

function CustomAppModal({ open, onClose, onCreated }: { open: boolean; onClose: () => void; onCreated: (stack: string) => void }) {
  const [name, setName] = useState("");
  const [compose, setCompose] = useState(COMPOSE_STARTER);
  const [saveTemplate, setSaveTemplate] = useState(false);
  const [report, setReport] = useState<Validation | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setReport(null);
      setError(null);
    }
  }, [open]);

  const check = async () => {
    if (!name) return setError("Give the app a name first.");
    setError(null);
    try {
      setReport(await api<Validation>(`/stacks/${encodeURIComponent(name)}/validate`, { body: { compose } }));
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const create = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const exists = await api(`/stacks/${encodeURIComponent(name)}`).then(
        () => true,
        (err: unknown) => !(err instanceof ApiError && err.status === 404),
      );
      if (exists) throw new Error(`An app named ${name} already exists. Choose another name or edit it from Containers.`);
      const res = await fetch(`/api/stacks/${encodeURIComponent(name)}`, {
        method: "PUT",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ compose }),
      });
      const data = (await res.json()) as Validation & { error?: string };
      if (!res.ok) {
        if (data.errors) setReport(data);
        throw new Error(data.error ?? "The compose file has errors.");
      }
      if (saveTemplate) {
        await api("/store/templates", { body: { title: name, compose } }).catch(() => undefined);
      }
      onCreated(name);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={820}
      title="Custom app"
      subtitle="Deploy any Docker Compose file. $AppID, $TZ, $PUID and $PGID are filled in for you."
      footer={
        <>
          <label className="mr-auto flex items-center gap-2 text-[13px] text-body">
            <input type="checkbox" checked={saveTemplate} onChange={(e) => setSaveTemplate(e.target.checked)} className="size-4 accent-teal" />
            Also save as an App Store template
          </label>
          <button type="button" className="btn btn-secondary" onClick={() => void check()}>
            Validate
          </button>
          <button type="submit" form="custom-form" className="btn" disabled={busy} aria-busy={busy}>
            {busy ? "Saving…" : "Deploy"}
          </button>
        </>
      }
    >
      <form id="custom-form" onSubmit={create} className="flex flex-col gap-4">
        <label className="field max-w-sm">
          App name
          <input required pattern="[a-z0-9][a-z0-9_\-]{0,62}" value={name} onChange={(e) => setName(e.target.value.toLowerCase())} placeholder="my-app" />
        </label>
        <label className="field">
          docker-compose.yml
          <textarea className="code-editor" spellCheck={false} value={compose} onChange={(e) => setCompose(e.target.value)} />
        </label>
        {error && <Notice tone="error">{error}</Notice>}
        <ValidationReport report={report} />
      </form>
    </Modal>
  );
}

export function ValidationReport({ report }: { report: Validation | null }) {
  if (!report) return null;
  return (
    <div className="flex flex-col gap-2">
      {report.valid && (
        <Notice tone="ok">
          Looks good · {report.services.length} service{report.services.length === 1 ? "" : "s"}: {report.services.join(", ")}
        </Notice>
      )}
      {report.errors.map((e) => (
        <Notice key={e} tone="error">
          {e}
        </Notice>
      ))}
      {report.warnings.map((w) => (
        <Notice key={w} tone="warn">
          {w}
        </Notice>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function AppStore() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const { stacks, refresh } = useStacks();
  const [apps, setApps] = useState<StoreApp[] | null>(null);
  const [sources, setSources] = useState<StoreSource[]>([]);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("All");
  const [selected, setSelected] = useState<StoreApp | null>(null);
  const [catalogsOpen, setCatalogsOpen] = useState(false);
  const [customOpen, setCustomOpen] = useState(false);
  const [run, setRun] = useState<RunRequest | null>(null);
  const [limit, setLimit] = useState(60);

  const load = useCallback(() => {
    void Promise.all([api<StoreApp[]>("/store/apps"), api<StoreSource[]>("/store/sources")])
      .then(([a, s]) => {
        setApps(a);
        setSources(s);
      })
      .catch(() => setApps([]));
  }, []);

  useEffect(() => {
    load();
    void refresh();
  }, [load, refresh]);
  useEffect(() => setLimit(60), [query, category]);

  // Popular apps that aren't installed yet, for the rotating banner.
  const featured = useMemo(() => {
    const pool = (apps ?? []).filter((a) => !installedStack(stacks, a));
    const out: StoreApp[] = [];
    for (const want of FEATURED_PICKS) {
      const hit = pool.find((a) => a.appId.toLowerCase().replace(/[^a-z0-9]/g, "") === want) ?? pool.find((a) => a.appId.toLowerCase().replace(/[^a-z0-9]/g, "").includes(want));
      if (hit && !out.some((o) => o.title === hit.title)) out.push(hit);
      if (out.length === 6) break;
    }
    if (out.length === 0) out.push(...pool.filter((a) => a.icon).slice(0, 5));
    return out;
  }, [apps, stacks]);

  const categories = useMemo(() => {
    const counts = new Map<string, number>();
    for (const a of apps ?? []) counts.set(a.category, (counts.get(a.category) ?? 0) + 1);
    return ["All", ...[...counts.entries()].sort((a, b) => b[1] - a[1]).slice(0, 9).map(([c]) => c)];
  }, [apps]);

  const q = query.trim().toLowerCase();
  const filtered = (apps ?? []).filter(
    (a) =>
      (category === "All" || a.category === category) &&
      (!q || a.title.toLowerCase().includes(q) || a.tagline.toLowerCase().includes(q) || a.appId.includes(q)),
  );

  const startInstall = (stack: string, title: string) => {
    setSelected(null);
    setRun({ stack, action: "up", title });
  };

  const runStack = run ? stacks.find((s) => s.name === run.stack) : undefined;
  const runPort = runStack ? stackWebPort(runStack) : null;

  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">App Store</h1>
            <HelpButton topic="apps" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">
            {apps === null
              ? "Loading…"
              : `${apps.length} apps from ${sources.length} catalog${sources.length === 1 ? "" : "s"}${sources.length ? ` · ${sources.map((x) => x.name).join(" and ")}` : ""}`}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          {isAdmin && (
            <>
              <button type="button" className="btn btn-secondary" onClick={() => setCatalogsOpen(true)}>
                <Icon name="layers" size={18} />
                Catalogs
              </button>
              <button type="button" className="btn" onClick={() => setCustomOpen(true)}>
                <Icon name="code" size={18} />
                Custom app
              </button>
            </>
          )}
        </div>
      </section>

      {apps !== null && apps.length === 0 && (
        <EmptyState
          icon="apps"
          title="Add a catalog to get started"
          action={
            isAdmin && (
              <button type="button" className="btn" onClick={() => setCatalogsOpen(true)}>
                Choose a catalog
              </button>
            )
          }
        >
          Feather installs apps from open CasaOS and Runtipi catalogs, or from your own Docker Compose files.
        </EmptyState>
      )}

      {apps !== null && apps.length > 0 && (
        <>
          {featured.length > 0 && !query && category === "All" && <FeaturedBanner apps={featured} onOpen={setSelected} isAdmin={isAdmin} />}

          <section className="card animate-enter p-4! [animation-delay:.16s] sm:p-6!">
          <div className="mb-5 flex flex-wrap items-center justify-between gap-3">
            <div className="seg seg-ink max-w-full overflow-x-auto no-scrollbar" role="group" aria-label="Category">
              {categories.map((c) => (
                <button key={c} type="button" aria-pressed={c === category} onClick={() => setCategory(c)}>
                  {c}
                </button>
              ))}
            </div>
            <label className="flex h-11 w-full items-center gap-2 rounded-full bg-subtle px-4 text-muted sm:w-72">
              <Icon name="search" size={17} />
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={`Search ${apps.length} apps`}
                aria-label="Search the App Store"
                className="min-w-0 flex-1 bg-transparent text-sm text-ink outline-none placeholder:text-muted"
              />
            </label>
          </div>

          <div className="grid grid-cols-[repeat(auto-fill,minmax(250px,1fr))] gap-3.5">
            {filtered.slice(0, limit).map((app, i) => {
              const stack = installedStack(stacks, app);
              const port = stack ? stackWebPort(stack) : null;
              return (
                <article
                  key={`${app.source}/${app.appId}`}
                  style={{ animationDelay: `${0.16 + Math.min(i, 12) * 0.025}s` }}
                  className="group flex animate-enter flex-col gap-3.5 rounded-[22px] bg-subtle p-[18px] transition-[transform,box-shadow,background-color] duration-300 ease-(--ease-feather) hover:-translate-y-[3px] hover:bg-surface hover:shadow-[var(--shadow-lift)]"
                >
                  <button type="button" onClick={() => setSelected(app)} className="flex items-center gap-3 text-left">
                    <span className="transition-transform duration-300 ease-(--ease-feather) group-hover:scale-105 group-hover:-rotate-3">
                      <AppIcon src={app.icon} name={app.title} />
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[15.5px] font-semibold">{app.title}</span>
                      <span className="block truncate text-xs text-muted">
                        {app.category} · {app.sourceName}
                      </span>
                    </span>
                    {stack && <span className="chip bg-green-soft text-green-ink">Installed</span>}
                  </button>
                  <p className="line-clamp-2 min-h-[39px] text-[13px] leading-normal text-body">{app.tagline || "No description provided."}</p>
                  <div className="mt-auto flex items-center justify-between gap-2">
                    <span className="font-mono text-[12.5px] text-muted">{app.port ? `:${app.port}` : app.format === "compose" ? "compose" : ""}</span>
                    {stack ? (
                      port && stack.state === "running" ? (
                        <a className="btn btn-secondary btn-sm" href={appUrl(port, stack.app.scheme, stack.app.path)} target="_blank" rel="noopener">
                          Open
                        </a>
                      ) : (
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => navigate("containers", stack.name)}>
                          Manage
                        </button>
                      )
                    ) : (
                      <button type="button" className="btn btn-secondary btn-sm" onClick={() => setSelected(app)}>
                        {isAdmin && <Icon name="download" size={14} />}
                        {isAdmin ? "Install" : "Details"}
                      </button>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
          {filtered.length > limit && (
            <div className="mt-6 flex justify-center">
              <button type="button" className="btn btn-secondary" onClick={() => setLimit((l) => l + 60)}>
                Show more apps <span className="text-muted">· {filtered.length - limit} left</span>
              </button>
            </div>
          )}
          {filtered.length === 0 && (
            <EmptyState icon="search" illustration="noResults" title="No apps match">
              Try another name or category.
            </EmptyState>
          )}
          </section>
        </>
      )}

      <CatalogsModal open={catalogsOpen} onClose={() => setCatalogsOpen(false)} onChanged={load} />
      <InstallModal app={selected} onClose={() => { setSelected(null); load(); }} onInstalled={startInstall} />
      <CustomAppModal
        open={customOpen}
        onClose={() => setCustomOpen(false)}
        onCreated={(stack) => {
          setCustomOpen(false);
          load();
          setRun({ stack, action: "up", title: stack });
        }}
      />
      <RunDialog
        request={run}
        onClose={() => setRun(null)}
        onFinished={() => void refresh()}
        doneAction={
          runPort ? (
            <a className="btn btn-secondary" href={appUrl(runPort, runStack?.app.scheme, runStack?.app.path)} target="_blank" rel="noopener">
              <Icon name="external" size={16} /> Open app
            </a>
          ) : null
        }
      />
    </>
  );
}

import { UpgradePreview } from "./ServerReports";
import { KpiCard } from "../components/widgets/StatCards";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { RunDialog, type RunRequest } from "../components/RunDialog";
import { AppIcon, EmptyState, Modal, Notice, OutputConsole, StateChip } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { formatBytes } from "../lib/format";
import { href, useRouteParam } from "../lib/router";
import { appUrl, openSocket } from "../lib/socket";
import type { ContainerInfo, ImageInfo, PortInfo, Stack, StackAction, StackDetail, Validation } from "../lib/types";
import { useAuth } from "../store/auth";
import { stackTitle, stackWebPort, useStacks } from "../store/stacks";
import { ValidationReport } from "./AppStore";
import { StackSecurityModal } from "./containers/StackSecurityModal";

type Tab = "stacks" | "containers" | "images";

function portsLabel(ports: PortInfo[]): string {
  const published = ports.filter((p) => p.public);
  if (published.length === 0) return "—";
  return published
    .slice(0, 3)
    .map((p) => `${p.public}${p.protocol === "udp" ? "/udp" : ""}`)
    .join(", ")
    .concat(published.length > 3 ? ` +${published.length - 3}` : "");
}

function ActionButton({ icon, label, onClick, tone }: { icon: IconName; label: string; onClick: () => void; tone?: "danger" }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      title={label}
      className={`icon-btn size-9! ${tone === "danger" ? "text-rose hover:bg-rose-soft!" : "text-body hover:text-ink"}`}
    >
      <Icon name={icon} size={17} />
    </button>
  );
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

function ComposeEditor({ stack, onClose, onSaved }: { stack: string | null; onClose: () => void; onSaved: (deploy: boolean) => void }) {
  const [detail, setDetail] = useState<StackDetail | null>(null);
  const [text, setText] = useState("");
  const [report, setReport] = useState<Validation | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setDetail(null);
    setReport(null);
    setError(null);
    if (!stack) return;
    api<StackDetail>(`/stacks/${encodeURIComponent(stack)}`)
      .then((d) => {
        setDetail(d);
        setText(d.compose);
      })
      .catch((err: unknown) => setError(errorMessage(err)));
  }, [stack]);

  const validate = async () => {
    if (!stack) return;
    setReport(await api<Validation>(`/stacks/${encodeURIComponent(stack)}/validate`, { body: { compose: text } }));
  };

  const save = async (deploy: boolean) => {
    if (!stack) return;
    setBusy(true);
    setError(null);
    try {
      const res = await fetch(`/api/stacks/${encodeURIComponent(stack)}`, {
        method: "PUT",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ compose: text }),
      });
      const data = (await res.json()) as Validation & { error?: string };
      if (!res.ok) {
        if (data.errors) setReport(data);
        throw new Error(data.error ?? "Fix the errors below before saving.");
      }
      onSaved(deploy);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const readOnly = detail ? !detail.writable : true;
  return (
    <Modal
      open={stack !== null}
      onClose={onClose}
      width={860}
      title={detail ? `Edit ${stackTitle(detail)}` : "Edit stack"}
      subtitle={detail?.composePath}
      footer={
        !readOnly && (
          <>
            <button type="button" className="btn btn-secondary mr-auto" onClick={() => void validate()}>
              Validate
            </button>
            <button type="button" className="btn btn-secondary" disabled={busy} onClick={() => void save(false)}>
              Save
            </button>
            <button type="button" className="btn" disabled={busy} onClick={() => void save(true)}>
              Save and redeploy
            </button>
          </>
        )
      }
    >
      {!detail && !error && <div className="h-80 animate-pulse rounded-2xl bg-subtle" />}
      {detail && (
        <div className="flex flex-col gap-3">
          {!detail.managed && (
            <Notice tone="info">This stack was created outside Feather (for example by ZimaOS or CasaOS). Changes are saved to its original file.</Notice>
          )}
          {readOnly && <Notice tone="warn">You can view this file but not change it.</Notice>}
          {stack && !readOnly && <UpgradePreview stack={stack} draft={text}/>}
          <textarea className="code-editor min-h-[420px]!" spellCheck={false} readOnly={readOnly} value={text} onChange={(e) => setText(e.target.value)} aria-label="Compose file" />
        </div>
      )}
      <div className="mt-3 flex flex-col gap-2">
        {error && <Notice tone="error">{error}</Notice>}
        <ValidationReport report={report} />
      </div>
    </Modal>
  );
}

function LogsDialog({ container, onClose }: { container: ContainerInfo | null; onClose: () => void }) {
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [tail, setTail] = useState("300");
  const [ended, setEnded] = useState<string | null>(null);

  useEffect(() => {
    if (!container) return;
    setLines([]);
    setEnded(null);
    const ws = openSocket(`/docker/containers/${container.id}/logs?tail=${tail}`);
    let buffer: { stream: string; text: string }[] = [];
    const flush = window.setInterval(() => {
      if (buffer.length === 0) return;
      const chunk = buffer;
      buffer = [];
      setLines((prev) => [...prev, ...chunk].slice(-5000));
    }, 150);
    ws.onmessage = (e) => {
      const frame = JSON.parse(e.data as string) as { stream?: string; text?: string; error?: string; end?: boolean };
      if (frame.text !== undefined) {
        for (const line of frame.text.replace(/\n$/, "").split("\n")) buffer.push({ stream: frame.stream ?? "stdout", text: line });
      } else if (frame.error) setEnded(frame.error);
      else if (frame.end) setEnded("The container stopped writing logs.");
    };
    ws.onclose = () => setEnded((prev) => prev ?? "Disconnected.");
    return () => {
      window.clearInterval(flush);
      ws.onclose = null;
      ws.close();
    };
  }, [container, tail]);

  return (
    <Modal
      open={container !== null}
      onClose={onClose}
      width={980}
      title={`Logs · ${container?.name ?? ""}`}
      subtitle={container?.image}
      footer={
        <>
          <label className="mr-auto flex items-center gap-2 text-[13px] text-body">
            Show last
            <select value={tail} onChange={(e) => setTail(e.target.value)} className="h-9 rounded-xl border border-line bg-surface px-2.5 text-[13px]">
              <option value="100">100 lines</option>
              <option value="300">300 lines</option>
              <option value="1000">1,000 lines</option>
              <option value="all">everything</option>
            </select>
          </label>
          <button type="button" className="btn" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {ended ? (
          <Notice tone="info">{ended}</Notice>
        ) : (
          <div className="flex items-center gap-2 text-[13px] text-body">
            <span className="live-dot" /> Following live output
          </div>
        )}
        <OutputConsole lines={lines} height={460} />
      </div>
    </Modal>
  );
}

function PullDialog({ image, onClose }: { image: string | null; onClose: () => void }) {
  const [layers, setLayers] = useState<Record<string, { status: string; current?: number; total?: number }>>({});
  const [lines, setLines] = useState<string[]>([]);
  const [result, setResult] = useState<{ ok: boolean; message?: string } | null>(null);

  useEffect(() => {
    if (!image) return;
    setLayers({});
    setLines([]);
    setResult(null);
    const ws = openSocket(`/docker/images/pull?image=${encodeURIComponent(image)}`);
    ws.onmessage = (e) => {
      const f = JSON.parse(e.data as string) as { id?: string; status?: string; current?: number; total?: number; done?: boolean; error?: string };
      if (f.done) setResult({ ok: true });
      else if (f.error) setResult({ ok: false, message: f.error });
      else if (f.id && f.status) setLayers((prev) => ({ ...prev, [f.id!]: { status: f.status!, current: f.current, total: f.total } }));
      else if (f.status) setLines((prev) => [...prev, f.status!]);
    };
    ws.onclose = () => setResult((prev) => prev ?? { ok: false, message: "Connection closed before the pull finished." });
    return () => {
      ws.onclose = null;
      ws.close();
    };
  }, [image]);

  return (
    <Modal open={image !== null} onClose={onClose} title={`Pull ${image ?? ""}`} footer={<button type="button" className="btn" onClick={onClose}>{result ? "Close" : "Hide"}</button>}>
      <div className="flex flex-col gap-3">
        {result?.ok && <Notice tone="ok">Image is up to date.</Notice>}
        {result && !result.ok && <Notice tone="error">{result.message}</Notice>}
        {!result && (
          <div className="flex items-center gap-2 text-[13px] text-body">
            <span className="live-dot" /> Downloading layers…
          </div>
        )}
        <ul className="flex flex-col gap-2">
          {Object.entries(layers).map(([id, layer]) => {
            const pct = layer.total ? Math.min(100, ((layer.current ?? 0) / layer.total) * 100) : layer.status.startsWith("Pull complete") || layer.status.startsWith("Already") ? 100 : 0;
            return (
              <li key={id} className="rounded-xl bg-subtle px-3 py-2 text-xs">
                <div className="flex justify-between gap-3">
                  <span className="font-mono">{id}</span>
                  <span className="text-muted">{layer.status}</span>
                </div>
                <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-line">
                  <div className="h-full rounded-full bg-teal transition-[width] duration-300" style={{ width: `${pct}%` }} />
                </div>
              </li>
            );
          })}
        </ul>
        {lines.length > 0 && <p className="text-xs text-muted">{lines[lines.length - 1]}</p>}
      </div>
    </Modal>
  );
}

interface Confirm {
  title: string;
  body: string;
  confirm: string;
  purgeOption?: boolean;
  run: (purge: boolean) => Promise<unknown>;
}

function ConfirmDialog({ confirm, onClose }: { confirm: Confirm | null; onClose: () => void }) {
  const [purge, setPurge] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setPurge(false);
    setError(null);
  }, [confirm]);
  const go = async () => {
    if (!confirm) return;
    setBusy(true);
    try {
      await confirm.run(purge);
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open={confirm !== null}
      onClose={onClose}
      width={480}
      title={confirm?.title}
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="btn bg-rose!" disabled={busy} onClick={() => void go()}>
            {busy ? "Working…" : confirm?.confirm}
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm text-body">
        <p>{confirm?.body}</p>
        {confirm?.purgeOption && (
          <label className="flex items-start gap-2.5 rounded-xl bg-rose-soft p-3 text-[13px] text-rose">
            <input type="checkbox" className="mt-0.5 size-4 accent-rose" checked={purge} onChange={(e) => setPurge(e.target.checked)} />
            Also delete the app's data folder. This cannot be undone.
          </label>
        )}
        {error && <Notice tone="error">{error}</Notice>}
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------------------
// Tabs
// ---------------------------------------------------------------------------

function StacksTab({
  stacks,
  highlight,
  isAdmin,
  onRun,
  onEdit,
  onSecurity,
  onConfirm,
}: {
  stacks: Stack[];
  highlight: string | null;
  isAdmin: boolean;
  onRun: (r: RunRequest) => void;
  onEdit: (name: string) => void;
  onSecurity: (name: string) => void;
  onConfirm: (c: Confirm) => void;
}) {
  const refs = useRef<Record<string, HTMLElement | null>>({});
  const refresh = useStacks((s) => s.refresh);
  useEffect(() => {
    if (highlight) refs.current[highlight]?.scrollIntoView({ behavior: "smooth", block: "center" });
  }, [highlight, stacks.length]);

  if (stacks.length === 0) {
    return (
      <EmptyState icon="layers" title="No stacks yet">
        Install an app from the App Store or deploy your own compose file. Stacks created by ZimaOS, CasaOS or the Docker CLI appear here automatically.
      </EmptyState>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      {stacks.map((stack, i) => {
        const title = stackTitle(stack);
        const port = stackWebPort(stack);
        const running = stack.state === "running" || stack.state === "partial";
        const run = (action: StackAction) => onRun({ stack: stack.name, action, title });
        return (
          <article
            key={stack.name}
            ref={(el) => {
              refs.current[stack.name] = el;
            }}
            style={{ animationDelay: `${0.12 + Math.min(i, 10) * 0.03}s` }}
            className={`card flex animate-enter flex-wrap items-center gap-4 p-4! ${highlight === stack.name ? "ring-2 ring-teal/40" : ""}`}
          >
            <AppIcon src={stack.app.icon} name={title} size={44} radius={14} />
            <div className="min-w-[180px] flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-display text-[15px] font-bold">{title}</h3>
                <StateChip state={stack.state} />
                {!stack.managed && <span className="chip bg-slate-soft text-body">External</span>}
              </div>
              <div className="mt-0.5 truncate text-xs text-muted">
                {stack.name} · {stack.containers.length} container{stack.containers.length === 1 ? "" : "s"}
                {stack.containers.length > 0 && ` · ports ${portsLabel(stack.containers.flatMap((c) => c.ports))}`}
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-1">
              {port && running && (
                <a className="btn btn-secondary btn-sm mr-1" href={appUrl(port, stack.app.scheme, stack.app.path)} target="_blank" rel="noopener">
                  <Icon name="external" size={15} /> Open
                </a>
              )}
              {isAdmin && (
                <>
                  {running ? (
                    <>
                      <ActionButton icon="restart" label="Restart" onClick={() => run("restart")} />
                      <ActionButton icon="stop" label="Stop" onClick={() => run("stop")} />
                    </>
                  ) : (
                    <ActionButton icon="play" label="Start" onClick={() => run(stack.state === "not_deployed" ? "up" : "start")} />
                  )}
                  <ActionButton icon="download" label="Update images and redeploy" onClick={() => run("update")} />
                  {stack.composePath && <ActionButton icon="shield" label="Permissions, limits & rollback" onClick={() => onSecurity(stack.name)} />}
                  {stack.composePath && <ActionButton icon="code" label="Edit compose file" onClick={() => onEdit(stack.name)} />}
                  <ActionButton
                    icon="trash"
                    label="Remove"
                    tone="danger"
                    onClick={() =>
                      onConfirm({
                        title: `Remove ${title}?`,
                        body: stack.managed
                          ? "Its containers are stopped and removed. Your app data in /DATA/AppData is kept unless you choose otherwise."
                          : "Its containers are stopped and removed. The original compose file and data are left in place.",
                        confirm: "Remove",
                        purgeOption: stack.managed,
                        run: (purge) => api(`/stacks/${encodeURIComponent(stack.name)}?purgeData=${purge}`, { method: "DELETE" }).then(() => refresh()),
                      })
                    }
                  />
                </>
              )}
            </div>
          </article>
        );
      })}
    </div>
  );
}

function ContainersTab({
  containers,
  isAdmin,
  onLogs,
  onConfirm,
  reload,
}: {
  containers: ContainerInfo[];
  isAdmin: boolean;
  onLogs: (c: ContainerInfo) => void;
  onConfirm: (c: Confirm) => void;
  reload: () => void;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const act = async (c: ContainerInfo, action: "start" | "stop" | "restart") => {
    setBusy(c.id);
    setError(null);
    try {
      await api(`/docker/containers/${c.id}/${action}`, { method: "POST" });
      reload();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  };

  if (containers.length === 0) return <EmptyState icon="box" illustration="noApps" title="No containers">Containers appear here once an app is deployed.</EmptyState>;

  return (
    <div className="card animate-enter p-2! [animation-delay:.12s]">
      {error && (
        <div className="p-2">
          <Notice tone="error">{error}</Notice>
        </div>
      )}
      <div className="overflow-x-auto">
        <table className="w-full min-w-[820px] text-[13px]">
          <thead>
            <tr className="text-left text-xs text-muted">
              <th className="px-3 py-2.5 font-medium">Name</th>
              <th className="px-3 py-2.5 font-medium">Image</th>
              <th className="px-3 py-2.5 font-medium">State</th>
              <th className="px-3 py-2.5 font-medium">Ports</th>
              <th className="px-3 py-2.5 font-medium">Stack</th>
              <th className="px-3 py-2.5 text-right font-medium">Actions</th>
            </tr>
          </thead>
          <tbody>
            {containers.map((c) => (
              <tr key={c.id} className={`border-t border-line-soft text-body transition-opacity ${busy === c.id ? "opacity-50" : ""}`}>
                <td className="px-3 py-2.5">
                  <div className="font-semibold text-ink">{c.name}</div>
                  <div className="text-xs text-muted">{c.status}</div>
                </td>
                <td className="max-w-[240px] truncate px-3 py-2.5 font-mono text-xs" title={c.image}>
                  {c.image}
                </td>
                <td className="px-3 py-2.5">
                  <StateChip state={c.state} />
                </td>
                <td className="px-3 py-2.5">{portsLabel(c.ports)}</td>
                <td className="px-3 py-2.5">{c.project ?? "—"}</td>
                <td className="px-3 py-1.5">
                  <div className="flex justify-end gap-0.5">
                    {isAdmin && (
                      <>
                        <ActionButton icon="doc" label="Logs" onClick={() => onLogs(c)} />
                        {c.state === "running" ? (
                          <>
                            <ActionButton icon="terminal" label="Open shell" onClick={() => (location.hash = href("terminal", c.id.slice(0, 12)))} />
                            <ActionButton icon="restart" label="Restart" onClick={() => void act(c, "restart")} />
                            <ActionButton icon="stop" label="Stop" onClick={() => void act(c, "stop")} />
                          </>
                        ) : (
                          <ActionButton icon="play" label="Start" onClick={() => void act(c, "start")} />
                        )}
                        <ActionButton
                          icon="trash"
                          label="Remove"
                          tone="danger"
                          onClick={() =>
                            onConfirm({
                              title: `Remove ${c.name}?`,
                              body: c.project
                                ? `This container belongs to the ${c.project} stack and will be recreated the next time the stack is deployed.`
                                : "The container is stopped and deleted. Its image and named volumes are kept.",
                              confirm: "Remove",
                              run: () => api(`/docker/containers/${c.id}?force=true`, { method: "DELETE" }).then(reload),
                            })
                          }
                        />
                      </>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function ImagesTab({ isAdmin, onPull, onConfirm }: { isAdmin: boolean; onPull: (image: string) => void; onConfirm: (c: Confirm) => void }) {
  const [images, setImages] = useState<ImageInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reference, setReference] = useState("");
  const load = useCallback(() => {
    api<ImageInfo[]>("/docker/images")
      .then((i) => {
        setImages(i);
        setError(null);
      })
      .catch((err: unknown) => setError(errorMessage(err)));
  }, []);
  useEffect(load, [load]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (reference.trim()) onPull(reference.trim());
  };

  return (
    <div className="flex flex-col gap-4">
      {isAdmin && (
        <form onSubmit={submit} className="card flex animate-enter flex-wrap items-end gap-3 [animation-delay:.1s]">
          <label className="field min-w-[260px] flex-1">
            Pull an image
            <input value={reference} onChange={(e) => setReference(e.target.value)} placeholder="lscr.io/linuxserver/jellyfin:latest" spellCheck={false} />
          </label>
          <button type="submit" className="btn">
            <Icon name="download" size={18} /> Pull
          </button>
          <button type="button" className="btn btn-secondary" onClick={load}>
            Refresh
          </button>
        </form>
      )}
      {error && <Notice tone="error">{error}</Notice>}
      {images && images.length === 0 && <EmptyState icon="layers" title="No images">Pulled images appear here.</EmptyState>}
      {images && images.length > 0 && (
        <div className="card animate-enter p-2! [animation-delay:.14s]">
          <div className="overflow-x-auto">
            <table className="w-full min-w-[640px] text-[13px]">
              <thead>
                <tr className="text-left text-xs text-muted">
                  <th className="px-3 py-2.5 font-medium">Image</th>
                  <th className="px-3 py-2.5 font-medium">Size</th>
                  <th className="px-3 py-2.5 font-medium">Created</th>
                  <th className="px-3 py-2.5 font-medium">In use</th>
                  <th className="px-3 py-2.5" />
                </tr>
              </thead>
              <tbody>
                {images.map((img) => (
                  <tr key={img.id} className="border-t border-line-soft text-body">
                    <td className="px-3 py-2.5">
                      <div className="font-mono text-xs font-semibold text-ink">{img.tags[0] ?? "<untagged>"}</div>
                      <div className="font-mono text-[11px] text-muted">{img.id.replace("sha256:", "").slice(0, 12)}</div>
                    </td>
                    <td className="px-3 py-2.5">{formatBytes(img.size)}</td>
                    <td className="px-3 py-2.5">{new Date(img.created * 1000).toLocaleDateString()}</td>
                    <td className="px-3 py-2.5">{img.containers > 0 ? `${img.containers} container${img.containers === 1 ? "" : "s"}` : "Unused"}</td>
                    <td className="px-3 py-1.5 text-right">
                      {isAdmin && (
                        <ActionButton
                          icon="trash"
                          label="Remove image"
                          tone="danger"
                          onClick={() =>
                            onConfirm({
                              title: "Remove image?",
                              body: `${img.tags[0] ?? img.id} will be deleted. Images used by containers cannot be removed.`,
                              confirm: "Remove",
                              run: () => api(`/docker/images/${encodeURIComponent(img.tags[0] ?? img.id)}`, { method: "DELETE" }).then(load),
                            })
                          }
                        />
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function Containers() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const highlight = useRouteParam();
  const { stacks, docker, refresh } = useStacks();
  const [tab, setTab] = useState<Tab>("stacks");
  const [containers, setContainers] = useState<ContainerInfo[]>([]);
  const [run, setRun] = useState<RunRequest | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [securityStack, setSecurityStack] = useState<string | null>(null);
  const [logs, setLogs] = useState<ContainerInfo | null>(null);
  const [pull, setPull] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);

  const reload = useCallback(() => {
    void refresh();
    api<ContainerInfo[]>("/docker/containers").then(setContainers).catch(() => setContainers([]));
  }, [refresh]);

  useEffect(() => {
    reload();
    const id = window.setInterval(reload, 5000);
    return () => window.clearInterval(id);
  }, [reload]);

  const tabs: { id: Tab; label: string; count?: number }[] = [
    { id: "stacks", label: "Stacks", count: stacks.length },
    { id: "containers", label: "Containers", count: containers.length },
    { id: "images", label: "Images" },
  ];

  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Containers</h1>
            <HelpButton topic="containers" showDirectory />
            {docker?.available && <span className="chip bg-slate-soft text-body">Docker {docker.version}</span>}
          </div>
          <p className="mt-1 text-sm text-muted">
            {stacks.filter((s) => s.state === "running").length} of {stacks.length} stacks running · {containers.filter((c) => c.state === "running").length} containers up
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg" role="tablist" aria-label="View">
            {tabs.map((t) => (
              <button key={t.id} type="button" role="tab" aria-selected={tab === t.id} onClick={() => setTab(t.id)}>
                {t.label}
                {t.count !== undefined && <span className="ml-1.5 opacity-60">· {t.count}</span>}
              </button>
            ))}
          </div>
          <button type="button" className="btn btn-secondary" onClick={() => reload()}>
            <Icon name="restart" size={17} className="ic-spin-hover" /> Refresh
          </button>
        </div>
      </section>

      <div className="mb-5 grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <KpiCard index={0} label="Stacks" icon="layers" value={String(stacks.length)} sub={`${stacks.filter((s) => s.state === "running").length} running`} />
        <KpiCard
          index={1}
          label="Containers"
          icon="box"
          value={String(containers.length)}
          sub={containers.every((c) => c.state === "running") ? "All up" : `${containers.filter((c) => c.state === "running").length} up`}
        />
        <KpiCard
          index={2}
          label="Docker engine"
          icon="cpu"
          value={docker?.available && docker.version ? docker.version.split(".").slice(0, 2).join(".") : "Off"}
          sub={docker?.available ? `v${docker.version}` : "Not reachable"}
        />
        <KpiCard index={3} label="External stacks" icon="external" value={String(stacks.filter((s) => !s.managed).length)} sub="Created outside Feather" />
      </div>

      {docker && !docker.available && (
        <div className="mb-5">
          <Notice tone="warn">Docker is not reachable: {docker.error ?? "unknown error"}. Install Docker Engine and make sure the service is running.</Notice>
        </div>
      )}

      {tab === "stacks" && (
        <StacksTab stacks={stacks} highlight={highlight} isAdmin={isAdmin} onRun={setRun} onEdit={setEditing} onSecurity={setSecurityStack} onConfirm={setConfirm} />
      )}
      {tab === "containers" && <ContainersTab containers={containers} isAdmin={isAdmin} onLogs={setLogs} onConfirm={setConfirm} reload={reload} />}
      {tab === "images" && <ImagesTab isAdmin={isAdmin} onPull={setPull} onConfirm={setConfirm} />}

      <RunDialog request={run} onClose={() => setRun(null)} onFinished={reload} />
      <ComposeEditor
        stack={editing}
        onClose={() => setEditing(null)}
        onSaved={(deploy) => {
          const name = editing;
          setEditing(null);
          reload();
          if (deploy && name) setRun({ stack: name, action: "up", title: name });
        }}
      />
      <LogsDialog container={logs} onClose={() => setLogs(null)} />
      <PullDialog image={pull} onClose={() => setPull(null)} />
      <StackSecurityModal stack={securityStack} onClose={() => setSecurityStack(null)} onChanged={reload} />
      <ConfirmDialog confirm={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

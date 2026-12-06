import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Icon } from "../../components/icons";
import { ConfirmDialog, Modal, Notice, type ConfirmRequest } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import type { NativeApp } from "../../lib/nativeApps";
import { filesHref, useRouteParam } from "../../lib/router";
import { useAuth } from "../../store/auth";
import { dateLabel, mediaPath, type Library, type MediaLibrary } from "./media";

export function MediaHeader({ app, children }: { app: NativeApp; children?: ReactNode }) {
  return (
    <header className="flex flex-wrap items-center justify-between gap-4">
      <div className="flex items-center gap-3">
        <span className={`flex size-12 shrink-0 items-center justify-center rounded-2xl ${app.tone}`}><Icon name={app.icon} size={25} /></span>
        <h1 className="font-display text-3xl font-extrabold tracking-tight sm:text-4xl">{app.name}</h1>
      </div>
      <div className="flex flex-wrap items-center gap-2">{children}</div>
    </header>
  );
}

export function MediaSearch({ model, placeholder }: { model: MediaLibrary; placeholder: string }) {
  return (
    <label className="flex h-10 items-center gap-2 rounded-full border border-line bg-subtle px-3 text-muted">
      <Icon name="search" size={16} />
      <input className="w-full min-w-0 bg-transparent text-sm text-ink outline-none" value={model.query}
        onChange={(event) => model.changeQuery(event.target.value)} placeholder={placeholder} aria-label={placeholder} maxLength={64} />
    </label>
  );
}

export function LibrarySelect({ model }: { model: MediaLibrary }) {
  return (
    <select value={model.library ?? ""} onChange={(event) => model.changeLibrary(event.target.value ? Number(event.target.value) : null)}
      aria-label="Library" className="max-w-48 rounded-full border border-line bg-surface px-3 py-2 text-sm">
      <option value="">All libraries</option>
      {model.libraries.map((library) => <option key={library.id} value={library.id}>{library.name}</option>)}
    </select>
  );
}

export function Pages({ model }: { model: MediaLibrary }) {
  if (!model.page || (!model.offset && model.page.nextOffset === null)) return null;
  return (
    <nav aria-label="Media pages" className="flex flex-wrap items-center justify-end gap-2 pt-4">
      <button type="button" className="btn btn-secondary btn-sm" disabled={!model.offset} onClick={() => model.setOffset(Math.max(0, model.offset - 48))}>Previous</button>
      <span className="px-2 text-sm text-muted">Page {Math.floor(model.offset / 48) + 1}</span>
      <button type="button" className="btn btn-secondary btn-sm" disabled={model.page.nextOffset === null}
        onClick={() => { if (model.page?.nextOffset != null) model.setOffset(model.page.nextOffset); }}>Next</button>
    </nav>
  );
}

interface ScanTask { jobId: string; libraryId: number }

const exampleFolders = { gallery: "/Media/Photos", movies: "/Media/Movies", music: "/Media/Music" };

export function LibraryManagement({ model }: { model: MediaLibrary }) {
  // Files links pass a folder path (it starts with "/"); other sub-routes are not paths.
  const routeParam = useRouteParam();
  const pathFromFiles = routeParam?.startsWith("/") ? routeParam : null;
  const role = useAuth((state) => state.user?.role);
  const [open, setOpen] = useState(Boolean(pathFromFiles));
  const [name, setName] = useState(() => pathFromFiles?.split("/").filter(Boolean).at(-1) ?? "");
  const [path, setPath] = useState(pathFromFiles ?? "");
  const [shared, setShared] = useState(false);
  const [working, setWorking] = useState(false);
  const [task, setTask] = useState<ScanTask | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const close = useCallback(() => setOpen(false), []);
  const reload = model.reload;

  useEffect(() => {
    if (!task) return;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const { job } = await api<{ job: { state: string; error: string | null } }>(`/v1/jobs/${task.jobId}?limit=1`);
        if (!active) return;
        if (job.state === "running") timer = window.setTimeout(() => void poll(), 900);
        else {
          setTask(null);
          setStatus(job.state === "succeeded" ? "Library scan finished." : null);
          setError(job.state === "succeeded" ? null : job.error || "The library scan was interrupted.");
          reload();
        }
      } catch (err) {
        if (!active) return;
        setTask(null);
        setError(errorMessage(err));
      }
    };
    void poll();
    return () => { active = false; window.clearTimeout(timer); };
  }, [task, reload]);

  const startScan = async (libraryId: number) => {
    setError(null);
    setStatus(null);
    setWorking(true);
    try {
      const { jobId } = await api<{ jobId: string }>(`${mediaPath(model.kind)}/libraries/${libraryId}/scan`, { method: "POST" });
      setTask({ jobId, libraryId });
    } catch (err) { setError(errorMessage(err)); }
    finally { setWorking(false); }
  };

  const addLibrary = async (event: FormEvent) => {
    event.preventDefault();
    setWorking(true);
    setError(null);
    try {
      const { id } = await api<{ id: number }>(`${mediaPath(model.kind)}/libraries`, { body: { name, path, shared } });
      setName(""); setPath(""); setShared(false);
      model.changeLibrary(id);
      reload();
      await startScan(id);
    } catch (err) { setError(errorMessage(err)); }
    finally { setWorking(false); }
  };

  const remove = (library: Library) => setConfirm({
    title: `Remove ${library.name}?`,
    body: "This removes the library index, favorites and playback positions for this library. Your source files stay in Feather Files.",
    confirmLabel: "Remove library", danger: true,
    run: async () => {
      await api(`${mediaPath(model.kind)}/libraries/${library.id}`, { method: "DELETE" });
      if (model.library === library.id) model.changeLibrary(null);
      reload();
    },
  });

  return (
    <>
      <button type="button" className="btn btn-secondary" onClick={() => setOpen(true)}>
        <Icon name="files" size={17} /> Libraries {task && <span className="live-dot" aria-label="Scanning" />}
      </button>
      <Modal open={open} onClose={close} title="Libraries" subtitle="Choose source folders from Feather Files.">
        <div className="grid gap-4">
          {error && <Notice tone="error">{error}</Notice>}
          {status && <Notice tone="ok">{status}</Notice>}
          {model.libraries.map((library) => (
            <div key={library.id} className="flex flex-wrap items-center justify-between gap-3 rounded-2xl bg-subtle p-3.5">
              <div className="min-w-0">
                <div className="font-semibold">{library.name} {library.shared && <span className="chip bg-green-soft text-green-ink">Shared</span>}</div>
                <a className="block truncate text-xs text-muted underline" href={filesHref(library.path)} onClick={close}>{library.path}</a>
                <p className="mt-1 text-xs text-muted">{library.itemCount} items · {library.lastScan ? `Scanned ${dateLabel(library.lastScan)}` : "Awaiting first scan"}</p>
              </div>
              {role !== "viewer" && library.manageable && (
                <div className="flex items-center gap-1.5">
                  <button type="button" disabled={working || !!task} className="btn btn-secondary btn-sm" onClick={() => void startScan(library.id)}>
                    {task?.libraryId === library.id ? "Scanning…" : "Scan"}
                  </button>
                  <button type="button" className="icon-btn size-9!" disabled={working || !!task} onClick={() => remove(library)} aria-label={`Remove ${library.name}`}><Icon name="trash" size={17} /></button>
                </div>
              )}
            </div>
          ))}
          {!model.libraries.length && role === "viewer" && <Notice>Ask an administrator to share a library.</Notice>}
          {role !== "viewer" && (
            <form onSubmit={(event) => void addLibrary(event)} className="grid gap-3 border-t border-line pt-4">
              <label className="field">Library name<input required value={name} maxLength={80} onChange={(event) => setName(event.target.value)} /></label>
              <label className="field">Folder path in Feather Files<input required value={path} maxLength={4096} placeholder={exampleFolders[model.kind]} onChange={(event) => setPath(event.target.value)} /></label>
              {role === "admin" && <label className="flex items-center gap-2 text-sm"><input type="checkbox" checked={shared} onChange={(event) => setShared(event.target.checked)} /> Share with signed-in Feather OS users</label>}
              <button type="submit" className="btn justify-self-end" disabled={working || !!task}><Icon name="plus" size={16} /> Add and scan</button>
            </form>
          )}
        </div>
      </Modal>
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

import { ShareReceipts } from "../../components/InsightCards";
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Icon } from "../../components/icons";
import { EmptyState, Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { useAuth } from "../../store/auth";

interface TrashItem {
  id: number;
  trashName: string;
  originalVirtualPath: string;
  isDir: boolean;
  sizeBytes: number;
  deletedBy: string | null;
  deletedAt: number;
}

interface ShareLinkPublic {
  id: number;
  token: string;
  virtualPath: string;
  createdBy: string | null;
  hasPassword: boolean;
  expiresAt: number | null;
  maxDownloads: number | null;
  downloadCount: number;
  createdAt: number;
}

interface SnapshotVersion {
  snapshot: string;
  created: string;
  relativePath: string;
  browsePath: string | null;
}

export function RecycleBinModal({
  open,
  onClose,
  onRestored,
}: {
  open: boolean;
  onClose: () => void;
  onRestored: () => void;
}) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [items, setItems] = useState<TrashItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const res = await api<{ items: TrashItem[] }>("/files/trash");
      setItems(res.items);
      setErr(null);
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (open) {
      setMsg(null);
      void load();
    }
  }, [open, load]);

  const restore = async (item: TrashItem) => {
    try {
      const res = await api<{ restoredPath: string }>(`/files/trash/${item.id}/restore`, { method: "POST" });
      setMsg(`Restored to ${res.restoredPath}`);
      await load();
      onRestored();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  const empty = async () => {
    try {
      await api("/files/trash/empty", { method: "POST" });
      setMsg("Recycle bin emptied.");
      await load();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={680}
      title="Recycle Bin"
      subtitle="Deleted files can be restored back to their original folder."
      footer={
        <>
          {isAdmin && items.length > 0 && (
            <button type="button" className="btn btn-secondary mr-auto text-rose!" onClick={() => void empty()}>
              Empty Recycle Bin
            </button>
          )}
          <button type="button" className="btn" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {msg && <Notice tone="ok">{msg}</Notice>}
        {err && <Notice tone="error">{err}</Notice>}
        {loading && <div className="text-sm text-muted">Loading…</div>}
        {!loading && items.length === 0 && (
          <EmptyState icon="trash" title="Recycle Bin is empty">
            Files moved to trash appear here until restored or permanently removed.
          </EmptyState>
        )}
        {items.length > 0 && (
          <div className="flex flex-col divide-y divide-line-soft">
            {items.map((item) => (
              <div key={item.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div className="min-w-0 flex-1">
                  <div className="truncate font-semibold text-ink">{item.originalVirtualPath}</div>
                  <div className="text-xs text-muted">
                    {item.isDir ? "Folder" : formatBytes(item.sizeBytes)} · deleted {new Date(item.deletedAt * 1000).toLocaleString()}
                  </div>
                </div>
                {isAdmin && (
                  <div className="flex items-center gap-1.5">
                    <button type="button" className="btn btn-secondary btn-sm" onClick={() => void restore(item)}>
                      Restore
                    </button>
                    <button
                      type="button"
                      className="icon-btn size-8! text-muted hover:text-rose"
                      aria-label="Delete permanently"
                      onClick={async () => {
                        await api(`/files/trash/${item.id}`, { method: "DELETE" });
                        await load();
                      }}
                    >
                      <Icon name="trash" size={15} />
                    </button>
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </Modal>
  );
}

export function ShareLinksModal({
  open,
  targetPath,
  onClose,
}: {
  open: boolean;
  targetPath: string | null;
  onClose: () => void;
}) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [links, setLinks] = useState<ShareLinkPublic[]>([]);
  const [password, setPassword] = useState("");
  const [expiresHours, setExpiresHours] = useState("24");
  const [maxDownloads, setMaxDownloads] = useState("");
  const [createdUrl, setCreatedUrl] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await api<{ links: ShareLinkPublic[] }>("/files/links");
      setLinks(res.links);
    } catch (e) {
      setErr(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    if (open) {
      setCreatedUrl(null);
      setErr(null);
      void load();
    }
  }, [open, load]);

  const create = async (e: FormEvent) => {
    e.preventDefault();
    if (!targetPath) return;
    setBusy(true);
    setErr(null);
    try {
      const res = await api<{ url: string }>("/files/links", {
        method: "POST",
        body: {
          path: targetPath,
          password: password.trim() || null,
          expiresInHours: expiresHours ? Number(expiresHours) : null,
          maxDownloads: maxDownloads ? Number(maxDownloads) : null,
        },
      });
      setCreatedUrl(`${location.origin}${res.url}`);
      setPassword("");
      await load();
    } catch (e2) {
      setErr(errorMessage(e2));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={680}
      title="Share links"
      subtitle={targetPath ? `Create link for ${targetPath}` : "Manage active expiring and password-protected links"}
      footer={
        <button type="button" className="btn" onClick={onClose}>
          Close
        </button>
      }
    >
      <div className="flex flex-col gap-4">
        {targetPath && isAdmin && (
          <form onSubmit={(e) => void create(e)} className="flex flex-col gap-3 rounded-2xl border border-line-soft bg-subtle/60 p-4">
            <div className="text-sm font-semibold text-ink">New public download link</div>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <label className="field">
                Expires in (hours)
                <input type="number" min={0} max={8760} value={expiresHours} onChange={(e) => setExpiresHours(e.target.value)} placeholder="24" />
              </label>
              <label className="field">
                Max downloads (optional)
                <input type="number" min={1} value={maxDownloads} onChange={(e) => setMaxDownloads(e.target.value)} placeholder="Unlimited" />
              </label>
              <label className="field">
                Password (optional)
                <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Optional Argon2id lock" />
              </label>
            </div>
            <div className="flex justify-end">
              <button type="submit" className="btn btn-sm" disabled={busy} aria-busy={busy}>
                {busy ? "Creating…" : "Create link"}
              </button>
            </div>
          </form>
        )}

        {createdUrl && (
          <Notice tone="ok">
            Link created: <code className="font-mono break-all">{createdUrl}</code>
          </Notice>
        )}
        {err && <Notice tone="error">{err}</Notice>}

        <div className="flex flex-col divide-y divide-line-soft">
          {links.length === 0 ? (
            <p className="text-sm text-muted">No active share links.</p>
          ) : (
            links.map((l) => (
              <div key={l.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="truncate font-semibold text-ink">{l.virtualPath}</span>
                    {l.hasPassword && <span className="chip bg-teal-soft text-teal">Password</span>}
                  </div>
                  <div className="mt-0.5 font-mono text-xs text-muted">/api/share/{l.token}</div>
                  <div className="text-xs text-muted">
                    Downloads: {l.downloadCount}
                    {l.maxDownloads ? ` / ${l.maxDownloads}` : ""}
                    {l.expiresAt ? ` · expires ${new Date(l.expiresAt * 1000).toLocaleString()}` : " · no expiry"}
                  </div>
                  <ShareReceipts kind="files" id={l.id} />
                </div>
                {isAdmin && (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm text-rose!"
                    onClick={async () => {
                      await api(`/files/links/${l.id}`, { method: "DELETE" });
                      await load();
                    }}
                  >
                    Revoke
                  </button>
                )}
              </div>
            ))
          )}
        </div>
      </div>
    </Modal>
  );
}

export function SnapshotVersionsModal({
  open,
  path,
  onClose,
}: {
  open: boolean;
  path: string;
  onClose: () => void;
}) {
  const [versions, setVersions] = useState<SnapshotVersion[]>([]);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setLoading(true);
    setErr(null);
    api<{ versions: SnapshotVersion[] }>(`/files/snapshots?path=${encodeURIComponent(path)}`)
      .then((res) => setVersions(res.versions))
      .catch((e: unknown) => setErr(errorMessage(e)))
      .finally(() => setLoading(false));
  }, [open, path]);

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={620}
      title="Snapshot versions"
      subtitle={`Snapshots covering ${path}`}
      footer={
        <button type="button" className="btn" onClick={onClose}>
          Close
        </button>
      }
    >
      <div className="flex flex-col gap-3">
        {loading && <div className="text-sm text-muted">Scanning ZFS snapshots…</div>}
        {err && <Notice tone="error">{err}</Notice>}
        {!loading && !err && versions.length === 0 && (
          <EmptyState icon="clock" title="No ZFS snapshots found">
            Create snapshots in Storage to browse previous versions of files in this directory.
          </EmptyState>
        )}
        {versions.length > 0 && (
          <div className="flex flex-col divide-y divide-line-soft">
            {versions.map((v, i) => (
              <div key={`${v.snapshot}-${i}`} className="flex items-center justify-between gap-3 py-2.5 text-sm">
                <div className="min-w-0">
                  <div className="font-mono text-xs font-semibold text-ink">{v.snapshot}</div>
                  <div className="text-xs text-muted">{v.relativePath || "/"}</div>
                </div>
                <span className="text-xs text-muted">{v.created}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </Modal>
  );
}

import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Icon } from "../../components/icons";
import { ConfirmDialog, type ConfirmRequest, EmptyState, Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import type { Disk } from "../../lib/types";
import { useAuth } from "../../store/auth";

interface ManagedVolume {
  id: number;
  name: string;
  adapter: string;
  deviceOrSources: string;
  mountPoint: string;
  encrypted: boolean;
  luksLocked: boolean;
  createdAt: number;
}

interface ImportablePool {
  name: string;
  id: string | null;
  state: string;
}

export function VolumesAdaptersTab({ disks, onPoolsChanged }: { disks: Disk[]; onPoolsChanged: () => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [volumes, setVolumes] = useState<ManagedVolume[]>([]);
  const [importable, setImportable] = useState<ImportablePool[]>([]);
  const [importNote, setImportNote] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);

  // Create volume modal
  const [createOpen, setCreateOpen] = useState(false);
  const [volName, setVolName] = useState("");
  const [adapter, setAdapter] = useState("btrfs");
  const [devicesText, setDevicesText] = useState("");
  const [parityDevice, setParityDevice] = useState("");
  const [encryptLuks, setEncryptLuks] = useState(false);
  const [luksPass, setLuksPass] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  // Unlock modal
  const [unlockVol, setUnlockVol] = useState<ManagedVolume | null>(null);
  const [unlockPass, setUnlockPass] = useState("");
  const [unlockErr, setUnlockErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [vRes, iRes] = await Promise.all([
        api<{ volumes: ManagedVolume[] }>("/storage/volumes"),
        api<{ available: boolean; note?: string; pools: ImportablePool[] }>("/storage/pools/importable"),
      ]);
      setVolumes(vRes.volumes);
      setImportable(iRes.pools);
      setImportNote(iRes.available ? null : (iRes.note ?? null));
    } catch (e) {
      setBanner({ tone: "error", text: errorMessage(e) });
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setErr(null);
    const devices = devicesText
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      const res = await api<{ mountPoint: string; warning?: string | null }>("/storage/volumes", {
        method: "POST",
        body: {
          name: volName.trim(),
          adapter,
          devices,
          parityDevice: parityDevice.trim() || null,
          encryptLuks2: encryptLuks,
          luksPassphrase: encryptLuks ? luksPass : null,
        },
      });
      setCreateOpen(false);
      setVolName("");
      setDevicesText("");
      setParityDevice("");
      setLuksPass("");
      setEncryptLuks(false);
      setBanner(
        res.warning
          ? { tone: "warn", text: `Saved under ${res.mountPoint}, but format reported: ${res.warning}` }
          : { tone: "ok", text: `Volume formatted and mounted at ${res.mountPoint}.` },
      );
      await load();
    } catch (e2) {
      setErr(errorMessage(e2));
    } finally {
      setBusy(false);
    }
  };

  const handleImport = async (poolName: string) => {
    setBanner(null);
    try {
      await api("/storage/pools/import", { method: "POST", body: { name: poolName } });
      setBanner({ tone: "ok", text: `Imported ZFS pool “${poolName}” under /DATA.` });
      await load();
      onPoolsChanged();
    } catch (e) {
      setBanner({ tone: "error", text: errorMessage(e) });
    }
  };

  const handleUnlock = async (e: FormEvent) => {
    e.preventDefault();
    if (!unlockVol) return;
    setUnlockErr(null);
    try {
      await api(`/storage/volumes/${unlockVol.id}/unlock`, { method: "POST", body: { passphrase: unlockPass } });
      setUnlockVol(null);
      setUnlockPass("");
      setBanner({ tone: "ok", text: `Unlocked LUKS2 volume “${unlockVol.name}”.` });
      await load();
    } catch (e2) {
      setUnlockErr(errorMessage(e2));
    }
  };

  const freeDisks = disks.filter((d) => d.usage === "free");

  return (
    <div className="flex flex-col gap-5">
      {banner && <Notice tone={banner.tone}>{banner.text}</Notice>}

      {/* Non-ZFS Storage Adapters & LUKS2 Volumes */}
      <section className="card flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="font-display text-base font-bold">Storage adapters &amp; LUKS2 data volumes</h2>
            <p className="text-xs text-muted">Btrfs, ext4, XFS, mergerfs + SnapRAID arrays, and optional LUKS2 encryption mounted under /DATA</p>
          </div>
          {isAdmin && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                setErr(null);
                setCreateOpen(true);
              }}
            >
              <Icon name="plus" size={14} /> New volume
            </button>
          )}
        </div>

        {volumes.length === 0 ? (
          <EmptyState icon="storage" title="No non-ZFS volumes configured">
            Format a disk with Btrfs, ext4, XFS, or combine folders with mergerfs + SnapRAID — optionally wrapped in LUKS2 encryption.
          </EmptyState>
        ) : (
          <div className="flex flex-col divide-y divide-line-soft">
            {volumes.map((v) => (
              <div key={v.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-semibold text-ink">{v.name}</span>
                    <span className="chip bg-slate-soft text-body uppercase">{v.adapter}</span>
                    {v.encrypted && (
                      <span className={`chip ${v.luksLocked ? "bg-amber-soft text-amber-ink" : "bg-teal-soft text-teal"}`}>
                        {v.luksLocked ? "LUKS2 Locked" : "LUKS2 Unlocked"}
                      </span>
                    )}
                  </div>
                  <div className="mt-1 font-mono text-xs text-muted">
                    {v.mountPoint} ← {v.deviceOrSources}
                  </div>
                </div>
                {isAdmin && (
                  <div className="flex items-center gap-2">
                    {v.encrypted &&
                      (v.luksLocked ? (
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => setUnlockVol(v)}>
                          Unlock
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          onClick={async () => {
                            try {
                              await api(`/storage/volumes/${v.id}/lock`, { method: "POST" });
                              setBanner({ tone: "ok", text: `Locked “${v.name}”.` });
                              await load();
                            } catch (e) {
                              setBanner({ tone: "error", text: errorMessage(e) });
                            }
                          }}
                        >
                          Lock
                        </button>
                      ))}
                    <button
                      type="button"
                      className="icon-btn size-8! text-muted hover:text-rose"
                      aria-label={`Remove ${v.name}`}
                      onClick={() =>
                        setConfirm({
                          title: `Remove volume record “${v.name}”?`,
                          body: "This removes the volume entry from Feather OS without wiping the underlying disk.",
                          confirmLabel: "Remove",
                          danger: true,
                          run: async () => {
                            await api(`/storage/volumes/${v.id}`, { method: "DELETE" });
                            await load();
                          },
                        })
                      }
                    >
                      <Icon name="trash" size={15} />
                    </button>
                  </div>
                )}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Importable ZFS Pools */}
      <section className="card flex flex-col gap-3">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h2 className="font-display text-base font-bold">Import existing ZFS pools</h2>
            <p className="text-xs text-muted">Discover exported or migrated OpenZFS pools and import them under /DATA</p>
          </div>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => void load()}>
            Rescan
          </button>
        </div>
        {importNote && <Notice tone="info">{importNote}</Notice>}
        {!importNote && importable.length === 0 && (
          <p className="text-sm text-muted">No unimported ZFS pools detected on attached disks.</p>
        )}
        {importable.length > 0 && (
          <div className="flex flex-col divide-y divide-line-soft">
            {importable.map((p) => (
              <div key={p.name} className="flex items-center justify-between gap-3 py-2.5">
                <div>
                  <span className="text-sm font-semibold text-ink">{p.name}</span>
                  <span className="ml-2 chip bg-slate-soft text-body">{p.state}</span>
                  {p.id && <span className="ml-2 font-mono text-xs text-muted">id {p.id}</span>}
                </div>
                {isAdmin && (
                  <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleImport(p.name)}>
                    Import pool
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Create Volume Modal */}
      <Modal
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        title="New storage adapter volume"
        subtitle="Mounted under /DATA/<name> via feather-agent."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setCreateOpen(false)}>
              Cancel
            </button>
            <button type="submit" form="create-vol-form" className="btn" disabled={busy} aria-busy={busy}>
              {busy ? "Formatting…" : "Create volume"}
            </button>
          </>
        }
      >
        <form id="create-vol-form" onSubmit={(e) => void handleCreate(e)} className="flex flex-col gap-3.5">
          <div className="grid grid-cols-2 gap-3">
            <label className="field">
              Volume name
              <input value={volName} onChange={(e) => setVolName(e.target.value)} placeholder="e.g. media_btrfs" required />
            </label>
            <label className="field">
              Filesystem / Adapter
              <select value={adapter} onChange={(e) => setAdapter(e.target.value)}>
                <option value="btrfs">Btrfs</option>
                <option value="ext4">ext4</option>
                <option value="xfs">XFS</option>
                <option value="mergerfs">mergerfs + SnapRAID</option>
              </select>
            </label>
          </div>
          <label className="field">
            {adapter === "mergerfs" ? "Source mount folders (one per line)" : "Block device path(s) (e.g. /dev/sdb)"}
            <textarea
              rows={2}
              value={devicesText}
              onChange={(e) => setDevicesText(e.target.value)}
              placeholder={adapter === "mergerfs" ? "/mnt/disk1\n/mnt/disk2" : freeDisks[0]?.path ?? "/dev/sdb"}
              required
              spellCheck={false}
            />
          </label>
          {adapter === "mergerfs" && (
            <label className="field">
              SnapRAID parity file path (optional)
              <input
                value={parityDevice}
                onChange={(e) => setParityDevice(e.target.value)}
                placeholder="/mnt/parity/snapraid.parity"
                spellCheck={false}
              />
            </label>
          )}
          {adapter !== "mergerfs" && (
            <>
              <label className="flex items-center gap-2.5 text-[13px] text-body">
                <input
                  type="checkbox"
                  className="size-4 accent-teal"
                  checked={encryptLuks}
                  onChange={(e) => setEncryptLuks(e.target.checked)}
                />
                Encrypt block device with LUKS2 before formatting
              </label>
              {encryptLuks && (
                <label className="field">
                  LUKS2 passphrase (min 10 chars, piped via stdin only)
                  <input type="password" value={luksPass} onChange={(e) => setLuksPass(e.target.value)} minLength={10} required />
                </label>
              )}
            </>
          )}
          {err && <Notice tone="error">{err}</Notice>}
        </form>
      </Modal>

      {/* Unlock LUKS2 Modal */}
      <Modal
        open={unlockVol !== null}
        onClose={() => setUnlockVol(null)}
        width={460}
        title={unlockVol ? `Unlock ${unlockVol.name}` : "Unlock"}
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setUnlockVol(null)}>
              Cancel
            </button>
            <button type="submit" form="unlock-luks-form" className="btn">
              Unlock
            </button>
          </>
        }
      >
        <form id="unlock-luks-form" onSubmit={(e) => void handleUnlock(e)} className="flex flex-col gap-3">
          <label className="field">
            LUKS2 passphrase
            <input type="password" value={unlockPass} onChange={(e) => setUnlockPass(e.target.value)} required />
          </label>
          {unlockErr && <Notice tone="error">{unlockErr}</Notice>}
        </form>
      </Modal>

      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

export function PoolLifecycleModal({
  mode,
  poolName,
  onClose,
  onDone,
}: {
  mode: "replace" | "expand" | null;
  poolName: string | null;
  onClose: () => void;
  onDone: () => void;
}) {
  const [oldDev, setOldDev] = useState("");
  const [newDev, setNewDev] = useState("");
  const [layout, setLayout] = useState("mirror");
  const [expandDevs, setExpandDevs] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!poolName || !mode) return;
    setBusy(true);
    setErr(null);
    try {
      if (mode === "replace") {
        await api(`/storage/pools/${encodeURIComponent(poolName)}/replace`, {
          method: "POST",
          body: { oldDevice: oldDev.trim(), newDevice: newDev.trim() },
        });
      } else {
        const devices = expandDevs
          .split(/[\n,]/)
          .map((s) => s.trim())
          .filter(Boolean);
        await api(`/storage/pools/${encodeURIComponent(poolName)}/expand`, {
          method: "POST",
          body: { layout, devices },
        });
      }
      onDone();
      onClose();
    } catch (e2) {
      setErr(errorMessage(e2));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={mode !== null && poolName !== null}
      onClose={onClose}
      width={520}
      title={mode === "replace" ? `Replace disk in ${poolName}` : `Expand pool ${poolName}`}
      subtitle="Executed via policy-checked zpool command on feather-agent."
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" form="pool-lifecycle-form" className="btn" disabled={busy}>
            {busy ? "Working…" : mode === "replace" ? "Start resilver" : "Add vdev"}
          </button>
        </>
      }
    >
      <form id="pool-lifecycle-form" onSubmit={(e) => void submit(e)} className="flex flex-col gap-3.5">
        {mode === "replace" ? (
          <>
            <label className="field">
              Old / failed device path
              <input value={oldDev} onChange={(e) => setOldDev(e.target.value)} placeholder="/dev/disk/by-id/..." required spellCheck={false} />
            </label>
            <label className="field">
              Replacement device path
              <input value={newDev} onChange={(e) => setNewDev(e.target.value)} placeholder="/dev/disk/by-id/..." required spellCheck={false} />
            </label>
          </>
        ) : (
          <>
            <label className="field">
              Vdev layout
              <select value={layout} onChange={(e) => setLayout(e.target.value)}>
                <option value="mirror">Mirror</option>
                <option value="raidz1">RAIDZ1</option>
                <option value="raidz2">RAIDZ2</option>
                <option value="spare">Hot spare</option>
                <option value="cache">L2ARC Cache</option>
                <option value="stripe">Single / Stripe</option>
              </select>
            </label>
            <label className="field">
              Device paths (one per line, /dev/…)
              <textarea rows={3} value={expandDevs} onChange={(e) => setExpandDevs(e.target.value)} placeholder="/dev/sdc\n/dev/sdd" required spellCheck={false} />
            </label>
          </>
        )}
        {err && <Notice tone="error">{err}</Notice>}
      </form>
    </Modal>
  );
}

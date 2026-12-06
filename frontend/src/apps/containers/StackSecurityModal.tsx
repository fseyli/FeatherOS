import { RecoveryCoverage } from "../ServerReports";
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { EmptyState, Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { useAuth } from "../../store/auth";

interface PermissionItem {
  service: string;
  risk: "high" | "medium" | "low";
  kind: string;
  label: string;
  detail: string;
}

interface ServiceSecuritySummary {
  service: string;
  image: string | null;
  digestPinned: boolean;
  memLimit: string | null;
  cpus: string | null;
  privileged: boolean;
  hostNetwork: boolean;
}

interface PermissionSheet {
  riskLevel: "low" | "medium" | "high";
  allDigestsPinned: boolean;
  services: ServiceSecuritySummary[];
  permissions: PermissionItem[];
}

interface StackRevisionSummary {
  id: number;
  note: string | null;
  createdBy: string | null;
  createdAt: number;
}

export function StackSecurityModal({
  stack,
  onClose,
  onChanged,
}: {
  stack: string | null;
  onClose: () => void;
  onChanged: () => void;
}) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [tab, setTab] = useState<"permissions" | "revisions">("permissions");
  const [sheet, setSheet] = useState<PermissionSheet | null>(null);
  const [revisions, setRevisions] = useState<StackRevisionSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [editSvc, setEditSvc] = useState<string | null>(null);
  const [memInput, setMemInput] = useState("");
  const [cpuInput, setCpuInput] = useState("");

  const load = useCallback(async () => {
    if (!stack) return;
    setLoading(true);
    try {
      const res = await api<{ permissions: PermissionSheet; revisions: StackRevisionSummary[] }>(
        `/stacks/${encodeURIComponent(stack)}/security`,
      );
      setSheet(res.permissions);
      setRevisions(res.revisions);
      setErr(null);
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setLoading(false);
    }
  }, [stack]);

  useEffect(() => {
    if (stack) {
      setTab("permissions");
      setMsg(null);
      setEditSvc(null);
      void load();
    }
  }, [stack, load]);

  const pinDigests = async () => {
    if (!stack) return;
    setMsg(null);
    setErr(null);
    try {
      const res = await api<{ pinned: number }>(`/stacks/${encodeURIComponent(stack)}/pin-digests`, {
        method: "POST",
        body: { digests: {} },
      });
      setMsg(
        res.pinned > 0
          ? `Pinned ${res.pinned} image(s) to immutable sha256 digests.`
          : "No local Docker image digests found to pin (pull the stack images first).",
      );
      await load();
      onChanged();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  const saveLimits = async () => {
    if (!stack || !editSvc) return;
    setErr(null);
    setMsg(null);
    try {
      await api(`/stacks/${encodeURIComponent(stack)}/limits`, {
        method: "POST",
        body: {
          service: editSvc,
          memLimit: memInput.trim(),
          cpus: cpuInput.trim() ? Number(cpuInput) : 0,
        },
      });
      setMsg(`Updated resource limits for ${editSvc}. Redeploy stack to apply.`);
      setEditSvc(null);
      await load();
      onChanged();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  const rollback = async (revId: number) => {
    if (!stack) return;
    setErr(null);
    setMsg(null);
    try {
      await api(`/stacks/${encodeURIComponent(stack)}/rollback/${revId}`, { method: "POST" });
      setMsg(`Rolled back compose file to revision #${revId}. Redeploy to apply.`);
      await load();
      onChanged();
    } catch (e) {
      setErr(errorMessage(e));
    }
  };

  return (
    <Modal
      open={stack !== null}
      onClose={onClose}
      width={740}
      title={stack ? `Security & Rollback · ${stack}` : "App Security"}
      subtitle="Permission sheet derived automatically from docker-compose.yml"
      footer={
        <button type="button" className="btn" onClick={onClose}>
          Close
        </button>
      }
    >
      <div className="flex flex-col gap-4">
        <div className="flex gap-1.5 rounded-full bg-subtle p-1">
          <button
            type="button"
            onClick={() => setTab("permissions")}
            className={`flex-1 rounded-full py-1.5 text-xs font-semibold transition-colors ${
              tab === "permissions" ? "bg-ink text-white" : "text-body hover:text-ink"
            }`}
          >
            Permissions &amp; Limits
          </button>
          <button
            type="button"
            onClick={() => setTab("revisions")}
            className={`flex-1 rounded-full py-1.5 text-xs font-semibold transition-colors ${
              tab === "revisions" ? "bg-ink text-white" : "text-body hover:text-ink"
            }`}
          >
            Revisions &amp; Rollback ({revisions.length})
          </button>
        </div>

        {stack && isAdmin && <RecoveryCoverage stack={stack}/>}
        {msg && <Notice tone="ok">{msg}</Notice>}
        {err && <Notice tone="error">{err}</Notice>}
        {loading && !sheet && <div className="text-sm text-muted">Analyzing compose file…</div>}

        {tab === "permissions" && sheet && (
          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-line-soft bg-subtle/60 p-3.5">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-sm font-semibold text-ink">Overall permission risk</span>
                <span
                  className={`chip uppercase ${
                    sheet.riskLevel === "high"
                      ? "bg-rose-soft text-rose"
                      : sheet.riskLevel === "medium"
                        ? "bg-amber-soft text-amber-ink"
                        : "bg-green-soft text-green-ink"
                  }`}
                >
                  {sheet.riskLevel}
                </span>
                <span className={`chip ${sheet.allDigestsPinned ? "bg-green-soft text-green-ink" : "bg-slate-soft text-body"}`}>
                  {sheet.allDigestsPinned ? "Digests pinned" : "Unpinned tags"}
                </span>
              </div>
              {isAdmin && (
                <div className="flex flex-wrap gap-1.5">
                  <button type="button" className="btn btn-secondary btn-sm" onClick={() => void pinDigests()}>
                    <Icon name="lock" size={14} /> Pin digests
                  </button>
                  {stack && (
                    <a href={`/api/stacks/${encodeURIComponent(stack)}/export-bundle`} className="btn btn-secondary btn-sm">
                      <Icon name="download" size={14} /> Export bundle
                    </a>
                  )}
                </div>
              )}
            </div>

            {sheet.permissions.length === 0 ? (
              <Notice tone="ok">No elevated host permissions requested (isolated container networking and /DATA storage only).</Notice>
            ) : (
              <div className="flex flex-col gap-2">
                {sheet.permissions.map((p, idx) => (
                  <div key={idx} className="rounded-2xl border border-line-soft bg-surface p-3">
                    <div className="flex items-center gap-2">
                      <span
                        className={`chip uppercase ${
                          p.risk === "high"
                            ? "bg-rose-soft text-rose"
                            : p.risk === "medium"
                              ? "bg-amber-soft text-amber-ink"
                              : "bg-slate-soft text-body"
                        }`}
                      >
                        {p.risk}
                      </span>
                      <span className="text-sm font-semibold text-ink">{p.label}</span>
                      <span className="font-mono text-xs text-muted">({p.service})</span>
                    </div>
                    <p className="mt-1 text-xs text-muted">{p.detail}</p>
                  </div>
                ))}
              </div>
            )}

            <div>
              <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">Services &amp; resource limits</h3>
              <div className="mt-2 flex flex-col divide-y divide-line-soft rounded-2xl border border-line-soft px-3.5">
                {sheet.services.map((s) => (
                  <div key={s.service} className="flex flex-wrap items-center justify-between gap-2 py-3 text-sm">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="font-semibold text-ink">{s.service}</span>
                        <span className={`chip ${s.digestPinned ? "bg-green-soft text-green-ink" : "bg-slate-soft text-muted"}`}>
                          {s.digestPinned ? "Pinned @sha256" : "Mutable tag"}
                        </span>
                      </div>
                      <div className="truncate font-mono text-xs text-muted">{s.image ?? "build"}</div>
                      <div className="mt-0.5 text-xs text-muted">
                        Memory limit: <strong>{s.memLimit ?? "Unlimited"}</strong> · CPUs: <strong>{s.cpus ?? "Unlimited"}</strong>
                      </div>
                    </div>
                    {isAdmin && (
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => {
                          setEditSvc(s.service);
                          setMemInput(s.memLimit ?? "");
                          setCpuInput(s.cpus ?? "");
                        }}
                      >
                        Set limits
                      </button>
                    )}
                  </div>
                ))}
              </div>
            </div>

            {editSvc && (
              <div className="flex flex-col gap-3 rounded-2xl border border-teal/40 bg-teal-soft/30 p-3.5">
                <div className="text-sm font-semibold text-ink">Resource limits for {editSvc}</div>
                <div className="grid grid-cols-2 gap-3">
                  <label className="field">
                    Memory limit (e.g. 512m, 2g; empty = unlimited)
                    <input value={memInput} onChange={(e) => setMemInput(e.target.value)} placeholder="1g" />
                  </label>
                  <label className="field">
                    CPU cores (e.g. 1.5; empty = unlimited)
                    <input type="number" step="0.25" min={0} value={cpuInput} onChange={(e) => setCpuInput(e.target.value)} placeholder="2.0" />
                  </label>
                </div>
                <div className="flex justify-end gap-2">
                  <button type="button" className="btn btn-secondary btn-sm" onClick={() => setEditSvc(null)}>
                    Cancel
                  </button>
                  <button type="button" className="btn btn-sm" onClick={() => void saveLimits()}>
                    Save limits
                  </button>
                </div>
              </div>
            )}
          </div>
        )}

        {tab === "revisions" && (
          <div className="flex flex-col gap-2">
            {revisions.length === 0 ? (
              <EmptyState icon="clock" title="No saved revisions yet">
                Edits, limit changes, and digest pins automatically save snapshots here for 1-click rollback.
              </EmptyState>
            ) : (
              <div className="flex flex-col divide-y divide-line-soft">
                {revisions.map((rev) => (
                  <div key={rev.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                    <div>
                      <span className="font-mono text-xs font-bold text-ink">#{rev.id}</span>
                      <span className="ml-2 font-medium text-ink">{rev.note ?? "Revision"}</span>
                      <div className="text-xs text-muted">
                        {rev.createdBy ?? "system"} · {new Date(rev.createdAt * 1000).toLocaleString()}
                      </div>
                    </div>
                    {isAdmin && (
                      <button type="button" className="btn btn-secondary btn-sm" onClick={() => void rollback(rev.id)}>
                        Rollback
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </Modal>
  );
}

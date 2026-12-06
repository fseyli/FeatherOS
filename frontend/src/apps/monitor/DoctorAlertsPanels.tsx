import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { ConfirmDialog, type ConfirmRequest, EmptyState, Modal, Notice } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { useAuth } from "../../store/auth";

export interface FixPlan {
  actionId: string;
  title: string;
  description: string;
  reversible: boolean;
  impact: string;
  steps: string[];
  target: string | null;
}

export interface DoctorFinding {
  id: string;
  severity: "critical" | "warning" | "info";
  category: string;
  title: string;
  summary: string;
  evidence: string;
  fixPlan: FixPlan | null;
}

export interface DoctorReport {
  healthScore: number;
  status: string;
  criticalCount: number;
  warningCount: number;
  infoCount: number;
  findings: DoctorFinding[];
}

interface DoctorFixLogRow {
  id: number;
  ts: number;
  ruleId: string;
  actionId: string;
  status: string;
  detail: string | null;
  username: string | null;
}

export interface SystemEvent {
  id: number;
  ts: number;
  severity: "critical" | "warning" | "info";
  category: string;
  title: string;
  detail: string | null;
  acknowledged: boolean;
}

interface NotificationChannel {
  id: number;
  name: string;
  kind: "ntfy" | "webhook" | "email" | string;
  target: string;
  hasSecret: boolean;
  minSeverity: string;
  enabled: boolean;
  quietStartHour: number | null;
  quietEndHour: number | null;
  createdAt: number;
  lastSentAt: number | null;
  lastError: string | null;
}

function formatWhen(epochSecs: number | null): string {
  if (!epochSecs) return "Never";
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return "Just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return new Date(epochSecs * 1000).toLocaleString();
}

function severityStyle(sev: string): { label: string; chip: string; dot: string } {
  switch (sev) {
    case "critical":
      return { label: "Critical", chip: "bg-rose-soft text-rose", dot: "bg-rose" };
    case "warning":
      return { label: "Warning", chip: "bg-amber-soft text-amber-ink", dot: "bg-amber" };
    default:
      return { label: "Info", chip: "bg-blue-soft text-blue", dot: "bg-blue" };
  }
}

// ---------------------------------------------------------------------------
// Feather Doctor Panel
// ---------------------------------------------------------------------------

export function DoctorPanel({ onReportUpdate }: { onReportUpdate?: (r: DoctorReport) => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [report, setReport] = useState<DoctorReport | null>(null);
  const [fixes, setFixes] = useState<DoctorFixLogRow[]>([]);
  const [checkedAt, setCheckedAt] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);
  const [preview, setPreview] = useState<{ ruleId: string; plan: FixPlan } | null>(null);
  const [applying, setApplying] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await api<{ report: DoctorReport; recentFixes: DoctorFixLogRow[]; checkedAt: number }>("/doctor/report");
      setReport(res.report);
      setFixes(res.recentFixes);
      setCheckedAt(res.checkedAt);
      onReportUpdate?.(res.report);
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, [onReportUpdate]);

  useEffect(() => {
    void load();
  }, [load]);

  const runDiagnosis = async () => {
    setBusy(true);
    setBanner(null);
    try {
      const res = await api<{ report: DoctorReport; checkedAt: number }>("/doctor/diagnose", { method: "POST" });
      setReport(res.report);
      setCheckedAt(res.checkedAt);
      onReportUpdate?.(res.report);
      setBanner({
        tone: res.report.criticalCount > 0 ? "error" : res.report.warningCount > 0 ? "warn" : "ok",
        text: `Diagnosis complete: health score ${res.report.healthScore}/100 (${res.report.findings.length} finding${res.report.findings.length === 1 ? "" : "s"}).`,
      });
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const applyFix = async () => {
    if (!preview) return;
    setApplying(true);
    setBanner(null);
    try {
      const res = await api<{ ok: boolean; status: string; detail: string }>("/doctor/fix", {
        method: "POST",
        body: {
          ruleId: preview.ruleId,
          actionId: preview.plan.actionId,
          target: preview.plan.target,
        },
      });
      setPreview(null);
      setBanner({ tone: res.ok ? "ok" : "error", text: res.detail });
      await load();
    } catch (err) {
      setBanner({ tone: "error", text: errorMessage(err) });
      setPreview(null);
    } finally {
      setApplying(false);
    }
  };

  if (loading && !report) {
    return (
      <div className="mt-16 flex justify-center">
        <span className="live-dot" />
      </div>
    );
  }

  const score = report?.healthScore ?? 100;
  const r = 42;
  const c = 2 * Math.PI * r;
  const offset = c * (1 - score / 100);

  return (
    <div className="flex flex-col gap-5">
      {banner && <Notice tone={banner.tone}>{banner.text}</Notice>}
      {error && <Notice tone="error">{error}</Notice>}

      <div className="grid grid-cols-12 gap-5">
        {/* Summary Card */}
        <section className="card col-span-12 flex flex-col gap-4 lg:col-span-4">
          <div className="flex items-center justify-between">
            <h2 className="font-display text-base font-bold">System health</h2>
            <span
              className={`chip ${
                report?.status === "healthy"
                  ? "bg-green-soft text-green-ink"
                  : report?.status === "critical"
                    ? "bg-rose-soft text-rose"
                    : "bg-amber-soft text-amber-ink"
              }`}
            >
              {report?.status === "healthy" ? "Healthy" : report?.status === "critical" ? "Action needed" : "Attention"}
            </span>
          </div>

          <div className="flex items-center gap-5">
            <div className="relative flex size-[104px] flex-none items-center justify-center">
              <svg className="-rotate-90" width="104" height="104" viewBox="0 0 104 104" aria-hidden="true">
                <circle cx="52" cy="52" r={r} fill="none" stroke="var(--surface-3)" strokeWidth="9" />
                <circle
                  cx="52"
                  cy="52"
                  r={r}
                  fill="none"
                  stroke={score >= 85 ? "var(--good-ink)" : score >= 55 ? "var(--color-amber)" : "var(--color-rose)"}
                  strokeWidth="9"
                  strokeLinecap="round"
                  strokeDasharray={c}
                  strokeDashoffset={offset}
                  style={{ transition: "stroke-dashoffset 0.5s ease" }}
                />
              </svg>
              <div className="absolute inset-0 flex flex-col items-center justify-center">
                <span className="font-display text-2xl font-extrabold tabular-nums">{score}</span>
                <span className="text-[11px] text-muted">/ 100</span>
              </div>
            </div>
            <div className="min-w-0">
              <div className="text-sm font-semibold text-ink">Feather Doctor</div>
              <p className="mt-1 text-xs leading-relaxed text-muted">
                Deterministic checks across storage, SMART, ZFS, thermals, power/UPS, firewall, and backups.
              </p>
              <div className="mt-2 text-[11px] text-muted">Checked: {formatWhen(checkedAt)}</div>
            </div>
          </div>

          <div className="grid grid-cols-3 gap-2 border-t border-line-soft pt-3 text-center">
            <div className="rounded-xl bg-subtle p-2.5">
              <div className="font-display text-lg font-extrabold text-rose">{report?.criticalCount ?? 0}</div>
              <div className="text-[11px] text-muted">Critical</div>
            </div>
            <div className="rounded-xl bg-subtle p-2.5">
              <div className="font-display text-lg font-extrabold text-amber-ink">{report?.warningCount ?? 0}</div>
              <div className="text-[11px] text-muted">Warnings</div>
            </div>
            <div className="rounded-xl bg-subtle p-2.5">
              <div className="font-display text-lg font-extrabold text-blue">{report?.infoCount ?? 0}</div>
              <div className="text-[11px] text-muted">Info</div>
            </div>
          </div>

          {isAdmin && (
            <button type="button" className="btn w-full justify-center" disabled={busy} aria-busy={busy} onClick={() => void runDiagnosis()}>
              <Icon name="shield" size={16} />
              {busy ? "Checking…" : "Run full diagnosis"}
            </button>
          )}
        </section>

        {/* Findings List */}
        <section className="card col-span-12 flex flex-col gap-4 lg:col-span-8">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="font-display text-base font-bold">Diagnostic findings</h2>
              <p className="text-xs text-muted">Every fix plan is previewed before execution and logged</p>
            </div>
          </div>

          {!report || report.findings.length === 0 ? (
            <EmptyState icon="shield" illustration="caughtUp" title="All checks passed">
              No storage, thermal, security, backup, or power issues were detected on this server.
            </EmptyState>
          ) : (
            <div className="flex flex-col gap-3">
              {report.findings.map((f) => {
                const st = severityStyle(f.severity);
                return (
                  <div key={f.id} className="rounded-2xl border border-line-soft bg-subtle/60 p-4">
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className={`chip ${st.chip}`}>{st.label}</span>
                          <span className="chip bg-surface text-body capitalize">{f.category}</span>
                          <span className="text-sm font-semibold text-ink">{f.title}</span>
                        </div>
                        <p className="mt-1.5 text-[13px] leading-relaxed text-body">{f.summary}</p>
                        <div className="mt-1.5 font-mono text-xs text-muted">{f.evidence}</div>
                      </div>
                      {f.fixPlan && isAdmin && (
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm flex-none"
                          onClick={() => setPreview({ ruleId: f.id, plan: f.fixPlan! })}
                        >
                          Preview fix plan
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Recent Applied Fixes */}
        {fixes.length > 0 && (
          <section className="card col-span-12">
            <h2 className="font-display text-base font-bold">Recent Doctor fix executions</h2>
            <div className="mt-3 flex flex-col divide-y divide-line-soft">
              {fixes.map((fix) => (
                <div key={fix.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-[13px]">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className={`chip ${fix.status === "applied" ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                      {fix.status}
                    </span>
                    <span className="font-mono text-xs font-semibold text-ink">{fix.actionId}</span>
                    <span className="text-body">{fix.detail ?? "—"}</span>
                  </div>
                  <span className="text-xs text-muted">
                    {fix.username ?? "system"} · {formatWhen(fix.ts)}
                  </span>
                </div>
              ))}
            </div>
          </section>
        )}
      </div>

      {/* Fix Plan Preview Modal */}
      <Modal
        open={preview !== null}
        onClose={() => setPreview(null)}
        title={preview?.plan.title ?? "Preview fix plan"}
        subtitle={preview ? `Action: ${preview.plan.actionId}` : undefined}
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setPreview(null)}>
              Cancel
            </button>
            <button type="button" className="btn" disabled={applying} onClick={() => void applyFix()}>
              {applying ? "Applying…" : "Apply fix"}
            </button>
          </>
        }
      >
        {preview && (
          <div className="flex flex-col gap-4 text-sm text-body">
            <p className="leading-relaxed">{preview.plan.description}</p>
            <div className="flex flex-wrap gap-2">
              <span className={`chip ${preview.plan.reversible ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"}`}>
                {preview.plan.reversible ? "Reversible" : "Non-reversible (safe cleanup)"}
              </span>
              {preview.plan.target && <span className="chip bg-slate-soft font-mono text-body">Target: {preview.plan.target}</span>}
            </div>
            <div>
              <div className="text-xs font-semibold tracking-wide text-muted uppercase">Planned steps</div>
              <ol className="mt-2 flex list-decimal flex-col gap-1.5 pl-5 text-[13px]">
                {preview.plan.steps.map((step, i) => (
                  <li key={i}>{step}</li>
                ))}
              </ol>
            </div>
            <Notice tone="info">
              <strong>Impact:</strong> {preview.plan.impact}
            </Notice>
          </div>
        )}
      </Modal>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Events Timeline & Notification Channels Panel
// ---------------------------------------------------------------------------

export function EventsAlertsPanel({ onUnreadChange }: { onUnreadChange?: (n: number) => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [events, setEvents] = useState<SystemEvent[]>([]);
  const [channels, setChannels] = useState<NotificationChannel[]>([]);
  const [sevFilter, setSevFilter] = useState<"all" | "critical" | "warning" | "info">("all");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);

  // Add channel modal
  const [modalOpen, setModalOpen] = useState(false);
  const [chName, setChName] = useState("");
  const [chKind, setChKind] = useState<"ntfy" | "webhook" | "email">("ntfy");
  const [chTarget, setChTarget] = useState("");
  const [chSecret, setChSecret] = useState("");
  const [chMinSev, setChMinSev] = useState("warning");
  const [chQuietStart, setChQuietStart] = useState("22");
  const [chQuietEnd, setChQuietEnd] = useState("7");
  const [chUseQuiet, setChUseQuiet] = useState(true);
  const [chBusy, setChBusy] = useState(false);
  const [chErr, setChErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const evRes = await api<{ events: SystemEvent[]; unread: number }>("/pulse/events");
      setEvents(evRes.events);
      onUnreadChange?.(evRes.unread);
      if (isAdmin) {
        const chRes = await api<{ channels: NotificationChannel[] }>("/pulse/channels");
        setChannels(chRes.channels);
      }
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, [isAdmin, onUnreadChange]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleAck = async (id: number) => {
    try {
      await api(`/pulse/events/${id}/ack`, { method: "POST" });
      await load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const handleAckAll = async () => {
    try {
      await api("/pulse/events/ack-all", { method: "POST" });
      await load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const handleAddChannel = async (e: React.FormEvent) => {
    e.preventDefault();
    setChBusy(true);
    setChErr(null);
    try {
      await api("/pulse/channels", {
        method: "POST",
        body: {
          name: chName.trim(),
          kind: chKind,
          target: chTarget.trim(),
          secret: chSecret.trim() || null,
          minSeverity: chMinSev,
          quietStartHour: chUseQuiet ? Number(chQuietStart) : null,
          quietEndHour: chUseQuiet ? Number(chQuietEnd) : null,
        },
      });
      setModalOpen(false);
      setChName("");
      setChTarget("");
      setChSecret("");
      setBanner({ tone: "ok", text: "Notification channel saved." });
      await load();
    } catch (err) {
      setChErr(errorMessage(err));
    } finally {
      setChBusy(false);
    }
  };

  const handleToggleChannel = async (ch: NotificationChannel) => {
    try {
      await api(`/pulse/channels/${ch.id}`, { method: "PATCH", body: { enabled: !ch.enabled } });
      await load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const handleTestChannel = async (ch: NotificationChannel) => {
    setBanner(null);
    try {
      const res = await api<{ sent: boolean; error?: string }>(`/pulse/channels/${ch.id}/test`, { method: "POST" });
      setBanner(
        res.sent
          ? { tone: "ok", text: `Test notification delivered to “${ch.name}”.` }
          : { tone: "warn", text: `Delivery to “${ch.name}” failed: ${res.error ?? "unknown error"}` },
      );
      await load();
    } catch (err) {
      setBanner({ tone: "error", text: errorMessage(err) });
    }
  };

  const visibleEvents = sevFilter === "all" ? events : events.filter((e) => e.severity === sevFilter);
  const unreadCount = events.filter((e) => !e.acknowledged).length;

  if (loading) {
    return (
      <div className="mt-16 flex justify-center">
        <span className="live-dot" />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-5">
      {banner && <Notice tone={banner.tone}>{banner.text}</Notice>}
      {error && <Notice tone="error">{error}</Notice>}

      <div className="grid grid-cols-12 gap-5">
        {/* Event Timeline */}
        <section className="card col-span-12 flex flex-col gap-4 lg:col-span-7">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="font-display text-base font-bold">Event timeline</h2>
              <p className="text-xs text-muted">Doctor findings, threshold alerts, and system events</p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <div className="flex gap-1 rounded-full border border-line bg-surface p-0.5 text-xs">
                {(["all", "critical", "warning", "info"] as const).map((sev) => (
                  <button
                    key={sev}
                    type="button"
                    onClick={() => setSevFilter(sev)}
                    className={`rounded-full px-2.5 py-1 font-medium capitalize transition-colors ${
                      sevFilter === sev ? "bg-ink text-white" : "text-body hover:text-ink"
                    }`}
                  >
                    {sev}
                  </button>
                ))}
              </div>
              {isAdmin && unreadCount > 0 && (
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleAckAll()}>
                  Ack all ({unreadCount})
                </button>
              )}
            </div>
          </div>

          {visibleEvents.length === 0 ? (
            <EmptyState icon="clock" title="No events recorded">
              Threshold alerts and Feather Doctor findings will appear here in chronological order.
            </EmptyState>
          ) : (
            <div className="flex flex-col divide-y divide-line-soft">
              {visibleEvents.map((ev) => {
                const st = severityStyle(ev.severity);
                return (
                  <div key={ev.id} className={`flex flex-wrap items-start justify-between gap-3 py-3 ${ev.acknowledged ? "opacity-65" : ""}`}>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className={`chip ${st.chip}`}>{st.label}</span>
                        <span className="chip bg-slate-soft text-body capitalize">{ev.category}</span>
                        <span className="text-sm font-semibold text-ink">{ev.title}</span>
                      </div>
                      {ev.detail && <div className="mt-1 text-xs text-muted">{ev.detail}</div>}
                    </div>
                    <div className="flex items-center gap-2">
                      <span className="text-xs text-muted">{formatWhen(ev.ts)}</span>
                      {isAdmin && !ev.acknowledged && (
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleAck(ev.id)}>
                          Ack
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Notification Channels */}
        <section className="card col-span-12 flex flex-col gap-4 lg:col-span-5">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="font-display text-base font-bold">Notification channels</h2>
              <p className="text-xs text-muted">ntfy, webhook, and email with quiet hours (critical always wakes)</p>
            </div>
            {isAdmin && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => {
                  setChErr(null);
                  setModalOpen(true);
                }}
              >
                <Icon name="plus" size={14} /> Add
              </button>
            )}
          </div>

          {!isAdmin ? (
            <Notice tone="info">Administrator role is required to manage alert delivery channels.</Notice>
          ) : channels.length === 0 ? (
            <EmptyState icon="network" title="No channels configured">
              Connect an ntfy topic or webhook URL to receive alerts when disks, backups, or thermals need attention.
            </EmptyState>
          ) : (
            <div className="flex flex-col gap-3">
              {channels.map((ch) => (
                <div key={ch.id} className="rounded-2xl border border-line-soft bg-subtle/60 p-3.5">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-semibold text-ink">{ch.name}</span>
                        <span className="chip bg-surface text-body uppercase">{ch.kind}</span>
                        <span className="chip bg-slate-soft text-body capitalize">≥ {ch.minSeverity}</span>
                      </div>
                      <div className="mt-1 truncate font-mono text-xs text-muted" title={ch.target}>
                        {ch.target}
                      </div>
                      <div className="mt-1 text-xs text-muted">
                        {ch.quietStartHour != null && ch.quietEndHour != null
                          ? `Quiet hours (UTC): ${String(ch.quietStartHour).padStart(2, "0")}:00–${String(ch.quietEndHour).padStart(2, "0")}:00`
                          : "No quiet hours"}
                        {ch.lastSentAt ? ` · Last sent ${formatWhen(ch.lastSentAt)}` : ""}
                      </div>
                      {ch.lastError && <div className="mt-1 text-xs text-rose">{ch.lastError}</div>}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        role="switch"
                        aria-checked={ch.enabled}
                        aria-label={`Toggle ${ch.name}`}
                        onClick={() => void handleToggleChannel(ch)}
                        className={`relative h-6 w-11 rounded-full transition-colors ${ch.enabled ? "bg-teal" : "bg-line"}`}
                      >
                        <span
                          className={`absolute top-0.5 left-0.5 size-5 rounded-full bg-surface shadow transition-transform ${
                            ch.enabled ? "translate-x-5" : "translate-x-0"
                          }`}
                        />
                      </button>
                      <button
                        type="button"
                        className="icon-btn size-8! text-muted hover:text-rose"
                        aria-label={`Delete ${ch.name}`}
                        onClick={() =>
                          setConfirm({
                            title: `Delete channel “${ch.name}”?`,
                            body: "Feather OS will stop sending notifications to this destination.",
                            confirmLabel: "Delete",
                            danger: true,
                            run: async () => {
                              await api(`/pulse/channels/${ch.id}`, { method: "DELETE" });
                              await load();
                            },
                          })
                        }
                      >
                        <Icon name="trash" size={15} />
                      </button>
                    </div>
                  </div>
                  <div className="mt-2.5 flex gap-2">
                    <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleTestChannel(ch)}>
                      Send test
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* Add Channel Modal */}
      <Modal
        open={modalOpen}
        onClose={() => setModalOpen(false)}
        title="Add notification channel"
        subtitle="Non-critical alerts are muted during quiet hours; critical alerts always deliver."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setModalOpen(false)}>
              Cancel
            </button>
            <button type="submit" form="add-channel-form" className="btn" disabled={chBusy}>
              {chBusy ? "Saving…" : "Save channel"}
            </button>
          </>
        }
      >
        <form id="add-channel-form" onSubmit={(e) => void handleAddChannel(e)} className="flex flex-col gap-3.5">
          <label className="field">
            Name
            <input value={chName} onChange={(e) => setChName(e.target.value)} placeholder="e.g. Phone ntfy" required />
          </label>
          <div className="grid grid-cols-2 gap-3">
            <label className="field">
              Channel type
              <select value={chKind} onChange={(e) => setChKind(e.target.value as "ntfy" | "webhook" | "email")}>
                <option value="ntfy">ntfy</option>
                <option value="webhook">Webhook (JSON POST)</option>
                <option value="email">Email (SMTP relay)</option>
              </select>
            </label>
            <label className="field">
              Minimum severity
              <select value={chMinSev} onChange={(e) => setChMinSev(e.target.value)}>
                <option value="info">Info</option>
                <option value="warning">Warning</option>
                <option value="critical">Critical only</option>
              </select>
            </label>
          </div>
          <label className="field">
            {chKind === "email" ? "Recipient email" : "Destination URL"}
            <input
              value={chTarget}
              onChange={(e) => setChTarget(e.target.value)}
              placeholder={
                chKind === "ntfy"
                  ? "https://ntfy.sh/my-feather-alerts"
                  : chKind === "webhook"
                    ? "https://hooks.example.com/feather"
                    : "admin@example.com"
              }
              required
              spellCheck={false}
            />
          </label>
          {chKind !== "email" && (
            <label className="field">
              Bearer token / webhook secret (optional)
              <input type="password" value={chSecret} onChange={(e) => setChSecret(e.target.value)} placeholder="Optional auth secret" />
            </label>
          )}
          <label className="flex items-center gap-2.5 text-[13px] text-body">
            <input type="checkbox" className="size-4 accent-teal" checked={chUseQuiet} onChange={(e) => setChUseQuiet(e.target.checked)} />
            Enable quiet hours (UTC)
          </label>
          {chUseQuiet && (
            <div className="grid grid-cols-2 gap-3">
              <label className="field">
                Start hour (0–23)
                <input type="number" min={0} max={23} value={chQuietStart} onChange={(e) => setChQuietStart(e.target.value)} />
              </label>
              <label className="field">
                End hour (0–23)
                <input type="number" min={0} max={23} value={chQuietEnd} onChange={(e) => setChQuietEnd(e.target.value)} />
              </label>
            </div>
          )}
          {chErr && <Notice tone="error">{chErr}</Notice>}
        </form>
      </Modal>

      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

import { BuddyCard } from "../components/InsightCards";
import { RecoveryCoverage } from "./ServerReports";
import { useStacks, stackTitle } from "../store/stacks";
import { useCallback, useEffect, useState } from "react";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { ConfirmDialog, type ConfirmRequest, EmptyState, Modal, Notice, OutputConsole } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { formatBytes } from "../lib/format";
import { nativeApps } from "../lib/nativeApps";
import { openSocket } from "../lib/socket";
import type { RunEvent } from "../lib/types";
import { useAuth } from "../store/auth";

interface BackupDestination {
  id: number;
  name: string;
  kind: string;
  target: string;
  offsite: boolean;
  keyId: string;
  createdAt: number;
  lastVerifiedAt: number | null;
  lastVerifyOk: boolean | null;
}

interface BackupJob {
  id: number;
  name: string;
  destinationId: number;
  destinationName: string;
  sourcePaths: string[];
  appAware: boolean;
  schedule: string;
  keepDaily: number;
  keepWeekly: number;
  keepMonthly: number;
  enabled: boolean;
  lastRunAt: number | null;
  lastStatus: string;
  lastSummary: string | null;
  lastBytes: number | null;
  lastDurationSecs: number | null;
}

interface BackupRun {
  id: number;
  jobId: number | null;
  destinationId: number | null;
  kind: string;
  status: string;
  startedAt: number;
  finishedAt: number | null;
  bytesProcessed: number | null;
  snapshotId: string | null;
  summary: string | null;
}

interface ReadinessFactor {
  id: string;
  label: string;
  points: number;
  maxPoints: number;
  ok: boolean;
  detail: string;
}

interface RecoveryReadiness {
  score: number;
  disclaimer: string;
  factors: ReadinessFactor[];
}

interface DayBucket {
  dayOffset: number;
  status: "success" | "partial" | "failed" | "none" | string;
}

interface BackupsOverview {
  lastBackupAt: number|null;
  lastVerifiedRestoreAt: number|null;
  readiness: RecoveryReadiness;
  destinations: BackupDestination[];
  jobs: BackupJob[];
  recentRuns: BackupRun[];
  dailyHistory: DayBucket[];
}

interface ResticSnapshot {
  id: string;
  shortId: string;
  time: string;
  hostname: string;
  paths: string[];
}

interface StreamJob {
  title: string;
  subtitle: string;
  wsPath: string;
}

function formatWhen(epochSecs: number | null): string {
  if (!epochSecs) return "Never";
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return "Just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  if (diff < 86400 * 14) return `${Math.floor(diff / 86400)}d ago`;
  return new Date(epochSecs * 1000).toLocaleDateString();
}

/** Splits a time-ago into a big figure and a unit for the black stat cards. */
function agoParts(epochSecs: number | null): { figure: string; unit: string } {
  if (!epochSecs) return { figure: "Never", unit: "" };
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - epochSecs);
  if (diff < 60) return { figure: "Just now", unit: "" };
  if (diff < 3600) return { figure: String(Math.floor(diff / 60)), unit: "min ago" };
  if (diff < 86400) return { figure: String(Math.floor(diff / 3600)), unit: Math.floor(diff / 3600) === 1 ? "hour ago" : "hours ago" };
  const days = Math.floor(diff / 86400);
  return { figure: String(days), unit: days === 1 ? "day ago" : "days ago" };
}

function BlackStat({ label, icon, epoch }: { label: string; icon: IconName; epoch: number | null }) {
  const { figure, unit } = agoParts(epoch);
  return (
    <section className="flex flex-col justify-between gap-5 rounded-[28px] bg-panel p-5 text-white lg:col-span-6">
      <div className="flex items-center justify-between gap-3">
        <p className="text-sm text-white/65">{label}</p>
        <span className="flex size-9 items-center justify-center rounded-xl bg-white/10"><Icon name={icon} size={18} /></span>
      </div>
      <div className="flex flex-wrap items-end justify-between gap-3">
        <p className="flex items-baseline">
          <span className="font-display text-[40px] font-extrabold leading-none tabular-nums">{figure}</span>
          {unit && <span className="ml-1.5 text-sm font-medium text-white/60">{unit}</span>}
        </p>
        {epoch ? (
          <span className="chip bg-white/10 text-white/80">
            {new Date(epoch * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}
          </span>
        ) : (
          <span className="chip bg-white/10 text-white/60">Not yet</span>
        )}
      </div>
    </section>
  );
}

function statusChip(status: string): { label: string; cls: string } {
  switch (status) {
    case "success":
      return { label: "Success", cls: "bg-green-soft text-green-ink" };
    case "partial":
      return { label: "Partial", cls: "bg-amber-soft text-amber-ink" };
    case "failed":
      return { label: "Failed", cls: "bg-rose-soft text-rose" };
    case "running":
      return { label: "Running", cls: "bg-blue-soft text-blue" };
    default:
      return { label: "Never run", cls: "bg-slate-soft text-muted" };
  }
}

const KIND_LABELS: Record<string, { label: string; placeholder: string }> = {
  local: { label: "Local folder", placeholder: "/mnt/backup-drive/feather-repo" },
  usb: { label: "External USB", placeholder: "/media/usb-backup/feather-repo" },
  s3: { label: "S3 / B2 / R2", placeholder: "s3:s3.us-west-002.backblazeb2.com/my-bucket/feather" },
  sftp: { label: "SFTP server", placeholder: "sftp:backup@nas.example.com:/srv/feather-repo" },
  feather: { label: "Remote Feather", placeholder: "rest:https://peer.local:8000/feather" },
};

function BackupStreamModal({
  job,
  onClose,
  onFinished,
}: {
  job: StreamJob | null;
  onClose: () => void;
  onFinished: () => void;
}) {
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [status, setStatus] = useState<"running" | "ok" | "failed">("running");
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (!job) return;
    setLines([]);
    setStatus("running");
    setMessage(null);
    let done = false;
    const finish = (ok: boolean, msg: string | null) => {
      if (done) return;
      done = true;
      setStatus(ok ? "ok" : "failed");
      setMessage(msg);
      onFinished();
    };
    const ws = openSocket(job.wsPath);
    ws.onmessage = (e) => {
      try {
        const ev = JSON.parse(e.data as string) as RunEvent;
        if (ev.type === "line") {
          setLines((prev) => [...prev, { stream: ev.stream, text: ev.text }]);
        } else if (ev.type === "done") {
          finish(ev.code === 0, ev.code === 0 ? null : `Exited with code ${ev.code}`);
          ws.close();
        } else if (ev.type === "error") {
          finish(false, ev.message);
          ws.close();
        }
      } catch {
        // Ignore malformed frames
      }
    };
    ws.onclose = () => finish(false, "Connection closed before completion.");
    return () => {
      done = true;
      ws.onclose = null;
      ws.close();
    };
  }, [job, onFinished]);

  return (
    <Modal
      open={job !== null}
      onClose={onClose}
      width={720}
      title={job ? job.title : ""}
      subtitle={job?.subtitle}
      footer={
        <button type="button" className={status === "running" ? "btn btn-secondary" : "btn"} onClick={onClose}>
          {status === "running" ? "Close" : "Done"}
        </button>
      }
    >
      <div className="flex flex-col gap-3">
        {status === "running" && (
          <div className="flex items-center gap-2.5 text-[13px] text-body">
            <span className="live-dot" />
            Running via privileged agent…
          </div>
        )}
        {status === "ok" && (
          <Notice tone="ok">
            <span className="inline-flex items-center gap-2">
              <Icon name="check" size={16} /> Completed successfully.
            </span>
          </Notice>
        )}
        {status === "failed" && message && <Notice tone="error">{message}</Notice>}
        <OutputConsole lines={lines} />
      </div>
    </Modal>
  );
}

export function Backup() {
  const [view, setView] = useState<"protection" | "activity" | "recovery">("protection");
  const stacks = useStacks(s => s.stacks);
  const [selectedApp,setSelectedApp] = useState("");
  useEffect(()=>{void useStacks.getState().refresh();},[]);
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [data, setData] = useState<BackupsOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "warn" | "info"; text: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  const [streamJob, setStreamJob] = useState<StreamJob | null>(null);

  // Add Destination modal
  const [destModal, setDestModal] = useState(false);
  const [destName, setDestName] = useState("");
  const [destKind, setDestKind] = useState("local");
  const [destTarget, setDestTarget] = useState("");
  const [destPass, setDestPass] = useState("");
  const [destOffsite, setDestOffsite] = useState(false);
  const [destBusy, setDestBusy] = useState(false);
  const [destErr, setDestErr] = useState<string | null>(null);

  // Add Job modal
  const [jobModal, setJobModal] = useState(false);
  const [jobName, setJobName] = useState("");
  const [jobDestId, setJobDestId] = useState<number>(0);
  const [jobPaths, setJobPaths] = useState("/DATA/AppData\n/DATA/Media");
  const [jobAppAware, setJobAppAware] = useState(true);
  const [jobSchedule, setJobSchedule] = useState("daily");
  const [keepDaily, setKeepDaily] = useState(7);
  const [keepWeekly, setKeepWeekly] = useState(4);
  const [keepMonthly, setKeepMonthly] = useState(6);
  const [jobBusy, setJobBusy] = useState(false);
  const [jobErr, setJobErr] = useState<string | null>(null);

  // Snapshots / Restore modal
  const [snapDest, setSnapDest] = useState<BackupDestination | null>(null);
  const [snaps, setSnaps] = useState<ResticSnapshot[]>([]);
  const [snapLoading, setSnapLoading] = useState(false);
  const [snapErr, setSnapErr] = useState<string | null>(null);
  const [restoreSnapId, setRestoreSnapId] = useState("");
  const [restoreTargetDir, setRestoreTargetDir] = useState("/DATA/Restore");

  // Recovery Bundle modal
  const [bundleModal, setBundleModal] = useState(false);
  const [bundleTab, setBundleTab] = useState<"export" | "inspect">("export");
  const [bundlePass, setBundlePass] = useState("");
  const [bundlePassConfirm, setBundlePassConfirm] = useState("");
  const [bundleJsonText, setBundleJsonText] = useState("");
  const [bundleInspectResult, setBundleInspectResult] = useState<string | null>(null);
  const [bundleBusy, setBundleBusy] = useState(false);
  const [bundleErr, setBundleErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!isAdmin) {
      setLoading(false);
      return;
    }
    try {
      const res = await api<BackupsOverview>("/backups/overview");
      setData(res);
      setError(null);
      if (res.destinations.length > 0 && jobDestId === 0) {
        setJobDestId(res.destinations[0]!.id);
      }
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, [isAdmin, jobDestId]);

  useEffect(() => {
    void load();
  }, [load]);

  const handleAddDest = async (e: React.FormEvent) => {
    e.preventDefault();
    setDestBusy(true);
    setDestErr(null);
    try {
      const res = await api<{ id: number; keyId: string; warning?: string | null }>("/backups/destinations", {
        method: "POST",
        body: {
          name: destName.trim(),
          kind: destKind,
          target: destTarget.trim(),
          passphrase: destPass,
          offsite: destOffsite || ["s3", "sftp", "feather"].includes(destKind),
        },
      });
      setDestModal(false);
      setDestName("");
      setDestTarget("");
      setDestPass("");
      setDestOffsite(false);
      setBanner(
        res.warning
          ? { tone: "warn", text: `Destination saved, but restic initialization reported: ${res.warning}` }
          : { tone: "ok", text: "Backup destination initialized and saved." },
      );
      await load();
    } catch (err) {
      setDestErr(errorMessage(err));
    } finally {
      setDestBusy(false);
    }
  };

  const handleAddJob = async (e: React.FormEvent) => {
    e.preventDefault();
    setJobBusy(true);
    setJobErr(null);
    const sourcePaths = jobPaths
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      await api("/backups/jobs", {
        method: "POST",
        body: {
          name: jobName.trim(),
          destinationId: jobDestId,
          sourcePaths,
          appAware: jobAppAware,
          schedule: jobSchedule,
          keepDaily,
          keepWeekly,
          keepMonthly,
        },
      });
      setJobModal(false);
      setJobName("");
      setBanner({ tone: "ok", text: "Backup job created." });
      await load();
    } catch (err) {
      setJobErr(errorMessage(err));
    } finally {
      setJobBusy(false);
    }
  };

  const handleToggleJob = async (job: BackupJob) => {
    try {
      await api(`/backups/jobs/${job.id}`, {
        method: "PATCH",
        body: { enabled: !job.enabled },
      });
      await load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const openSnapshots = async (dest: BackupDestination) => {
    setSnapDest(dest);
    setSnaps([]);
    setSnapErr(null);
    setRestoreSnapId("");
    setSnapLoading(true);
    try {
      const res = await api<{ snapshots?: ResticSnapshot[] }>(`/backups/destinations/${dest.id}/snapshots`);
      setSnaps(res.snapshots ?? []);
    } catch (err) {
      setSnapErr(errorMessage(err));
    } finally {
      setSnapLoading(false);
    }
  };

  const handleExportBundle = async (e: React.FormEvent) => {
    e.preventDefault();
    setBundleErr(null);
    if (bundlePass.length < 10) {
      setBundleErr("Passphrase must be at least 10 characters.");
      return;
    }
    if (bundlePass !== bundlePassConfirm) {
      setBundleErr("Passphrases do not match.");
      return;
    }
    setBundleBusy(true);
    try {
      const resp = await fetch("/api/backups/recovery-bundle", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ passphrase: bundlePass }),
      });
      if (!resp.ok) {
        let msg = resp.statusText;
        try {
          const j = (await resp.json()) as { error?: string };
          if (j.error) msg = j.error;
        } catch {
          // ignore
        }
        throw new Error(msg);
      }
      const text = await resp.text();
      const blob = new Blob([text], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "feather-recovery-bundle.json";
      a.click();
      URL.revokeObjectURL(url);
      setBundlePass("");
      setBundlePassConfirm("");
      setBundleModal(false);
      setBanner({ tone: "ok", text: "Encrypted Feather Recovery Bundle downloaded. Store it offline with your passphrase." });
      await load();
    } catch (err) {
      setBundleErr(errorMessage(err));
    } finally {
      setBundleBusy(false);
    }
  };

  const handleInspectBundle = async (e: React.FormEvent) => {
    e.preventDefault();
    setBundleErr(null);
    setBundleInspectResult(null);
    let parsed: unknown;
    try {
      parsed = JSON.parse(bundleJsonText);
    } catch {
      setBundleErr("Paste valid JSON from a feather-recovery-bundle.json file.");
      return;
    }
    setBundleBusy(true);
    try {
      const decrypted = await api<unknown>("/backups/recovery-bundle/inspect", {
        method: "POST",
        body: { bundle: parsed, passphrase: bundlePass },
      });
      setBundleInspectResult(JSON.stringify(decrypted, null, 2));
    } catch (err) {
      setBundleErr(errorMessage(err));
    } finally {
      setBundleBusy(false);
    }
  };

  if (!isAdmin) {
    return (
      <div className="mt-7">
        <Notice tone="warn">Administrator privileges are required to manage Feather BackUp.</Notice>
      </div>
    );
  }

  const score = data?.readiness.score ?? 0;
  const ringRadius = 46;
  const ringCircumference = 2 * Math.PI * ringRadius;
  const ringOffset = ringCircumference * (1 - Math.max(0, Math.min(100, score)) / 100);

  return (
    <div className="native-app-page mt-7 flex flex-col gap-6">
      {/* Header */}
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <div className="flex items-center gap-2.5">
            <span className={`flex size-12 items-center justify-center rounded-2xl ${nativeApps.backup.tone}`}><Icon name={nativeApps.backup.icon} size={24} /></span>
            <h1 className="page-title">{nativeApps.backup.name}</h1>
            <HelpButton topic="backup" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">
            {data
              ? `${data.jobs.length} ${data.jobs.length === 1 ? "job" : "jobs"} · ${data.destinations.length} ${data.destinations.length === 1 ? "destination" : "destinations"} · encrypted restic snapshots`
              : "Backup and recovery"}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg seg-ink" aria-label="BackUp views">
            <button type="button" aria-pressed={view === "protection"} onClick={() => setView("protection")}>Protection</button>
            <button type="button" aria-pressed={view === "activity"} onClick={() => setView("activity")}>Activity</button>
            <button type="button" aria-pressed={view === "recovery"} onClick={() => setView("recovery")}>Recovery</button>
          </div>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => {
              setBundleErr(null);
              setBundleInspectResult(null);
              setBundleTab("export");
              setBundleModal(true);
            }}
          >
            <Icon name="lock" size={16} />
            Recovery bundle
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => {
              setJobErr(null);
              if (data && data.destinations.length > 0 && !data.destinations.some((d) => d.id === jobDestId)) {
                setJobDestId(data.destinations[0]!.id);
              }
              setJobModal(true);
            }}
          >
            <Icon name="plus" size={16} />
            New backup job
          </button>
        </div>
      </div>

      {banner && <Notice tone={banner.tone}>{banner.text}</Notice>}
      {error && <Notice tone="error">{error}</Notice>}

      {loading && !data ? (
        <div className="grid grid-cols-1 gap-5 lg:grid-cols-12" role="status" aria-label="Loading backups">
          <div className="skeleton h-[150px] rounded-[28px] lg:col-span-6" />
          <div className="skeleton h-[150px] rounded-[28px] lg:col-span-6" />
          <div className="skeleton h-[420px] rounded-[28px] lg:col-span-5" />
          <div className="skeleton h-[420px] rounded-[28px] lg:col-span-7" />
        </div>
      ) : (
        data && (
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-12">
            <BlackStat label="Last completed backup" icon="cloudCheck" epoch={data.lastBackupAt} />
            <BlackStat label="Last verified restore" icon="restore" epoch={data.lastVerifiedRestoreAt} />
            {view === "protection" && <>
            <section className="flex flex-col gap-4 rounded-[28px] bg-panel p-5 text-white lg:col-span-5">
              <div className="flex items-center justify-between">
                <h2 className="font-display text-base font-bold">Recovery readiness</h2>
                <span className={`chip ${score >= 80 ? "bg-green-soft text-green-ink" : score >= 40 ? "bg-amber-soft text-amber-ink" : "bg-white/10 text-white"}`}>
                  {score >= 80 ? "Strong" : score >= 40 ? "Partial" : "Setup needed"}
                </span>
              </div>

              <div className="flex items-center gap-5">
                <div className="relative flex size-[112px] flex-none items-center justify-center">
                  <svg className="-rotate-90" width="112" height="112" viewBox="0 0 112 112" aria-hidden="true">
                    <circle cx="56" cy="56" r={ringRadius} fill="none" stroke="rgba(255,255,255,0.12)" strokeWidth="10" />
                    <circle
                      cx="56"
                      cy="56"
                      r={ringRadius}
                      fill="none"
                      stroke="#fff"
                      strokeWidth="10"
                      strokeLinecap="round"
                      strokeDasharray={ringCircumference}
                      strokeDashoffset={ringOffset}
                      style={{ transition: "stroke-dashoffset var(--d-ring) var(--ease-out)" }}
                    />
                  </svg>
                  <div className="absolute inset-0 flex flex-col items-center justify-center">
                    <span className="font-display text-[28px] font-extrabold tabular-nums">{score}</span>
                    <span className="text-[11px] font-medium text-white/60">of 100</span>
                  </div>
                </div>
                <p className="min-w-0 text-xs leading-relaxed text-white/65">{data.readiness.disclaimer}</p>
              </div>

              <ul className="flex flex-col gap-1.5">
                {data.readiness.factors.map((f) => (
                  <li
                    key={f.id}
                    className={`flex items-start gap-3 rounded-2xl px-3 py-2.5 ${f.ok ? "bg-white/[0.06]" : "bg-amber-soft/15"}`}
                  >
                    <span className={`mt-0.5 flex size-6 flex-none items-center justify-center rounded-full ${f.ok ? "bg-white text-[#171716]" : "bg-amber-soft text-amber-ink"}`}>
                      <Icon name={f.ok ? "check" : "alert"} size={14} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-[13px] font-semibold">{f.label}</div>
                      <div className="text-xs text-white/60">{f.detail}</div>
                    </div>
                    <span className="flex-none font-mono text-xs tabular-nums text-white/70">
                      {f.points}/{f.maxPoints}
                    </span>
                  </li>
                ))}
              </ul>
            </section>

            <section className="card flex flex-col gap-4 lg:col-span-7">
              <div className="flex items-center justify-between gap-3">
                <div>
                  <h2 className="font-display text-base font-bold">Jobs</h2>
                  <p className="text-xs text-muted">Scheduled and on-demand restic snapshots with retention pruning</p>
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => {
                    setJobErr(null);
                    setJobModal(true);
                  }}
                >
                  <Icon name="plus" size={14} /> Add job
                </button>
              </div>

              {data.jobs.length === 0 ? (
                <EmptyState
                  icon="clock"
                  title="No backup jobs yet"
                  action={
                    data.destinations.length === 0 ? (
                      <button type="button" className="btn btn-sm" onClick={() => setDestModal(true)}>
                        Add a destination first
                      </button>
                    ) : (
                      <button type="button" className="btn btn-sm" onClick={() => setJobModal(true)}>
                        Create your first job
                      </button>
                    )
                  }
                >
                  Create a job to back up <code>/DATA/AppData</code> and <code>/DATA/Media</code> to an encrypted restic repository.
                </EmptyState>
              ) : (
                <div className="flex flex-col divide-y divide-line-soft">
                  {data.jobs.map((job) => {
                    const chip = statusChip(job.lastStatus);
                    return (
                      <div key={job.id} className="flex flex-wrap items-center justify-between gap-4 py-3.5 first:pt-1 last:pb-1">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-semibold text-ink">{job.name}</span>
                            <span className={`chip ${chip.cls}`}>{chip.label}</span>
                            <span className="chip bg-slate-soft text-body capitalize">{job.schedule}</span>
                            {job.appAware && <span className="chip bg-teal-soft text-teal">App-aware</span>}
                          </div>
                          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
                            <span>To <strong className="font-medium text-body">{job.destinationName}</strong></span>
                            <span>·</span>
                            <span className="font-mono">{job.sourcePaths.join(", ")}</span>
                            <span>·</span>
                            <span>Last run: {formatWhen(job.lastRunAt)}</span>
                            {job.lastBytes != null && <span>· {formatBytes(job.lastBytes)}</span>}
                          </div>
                          {job.lastSummary && (
                            <div className="mt-0.5 text-xs text-muted">{job.lastSummary}</div>
                          )}
                        </div>
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            className="btn btn-secondary btn-sm"
                            onClick={() =>
                              setStreamJob({
                                title: `Backup: ${job.name}`,
                                subtitle: `restic backup -> ${job.destinationName}`,
                                wsPath: `/backups/jobs/${job.id}/run`,
                              })
                            }
                          >
                            <Icon name="play" size={14} /> Run now
                          </button>
                          <button
                            type="button"
                            role="switch"
                            aria-checked={job.enabled}
                            aria-label={job.enabled ? `Disable ${job.name}` : `Enable ${job.name}`}
                            onClick={() => void handleToggleJob(job)}
                            className={`relative h-6 w-11 rounded-full transition-colors ${job.enabled ? "bg-teal" : "bg-line"}`}
                          >
                            <span
                              className={`absolute top-0.5 left-0.5 size-5 rounded-full bg-surface shadow transition-transform ${
                                job.enabled ? "translate-x-5" : "translate-x-0"
                              }`}
                            />
                          </button>
                          <button
                            type="button"
                            className="icon-btn size-8! text-muted hover:text-rose"
                            aria-label={`Delete ${job.name}`}
                            onClick={() =>
                              setConfirm({
                                title: `Delete backup job “${job.name}”?`,
                                body: "This removes the scheduled job from Feather OS. Existing snapshots already written to your destination are not deleted.",
                                confirmLabel: "Delete job",
                                danger: true,
                                run: async () => {
                                  await api(`/backups/jobs/${job.id}`, { method: "DELETE" });
                                  await load();
                                },
                              })
                            }
                          >
                            <Icon name="trash" size={15} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
            </>}

            {view === "recovery" && <>
            <section className="card flex flex-col gap-4 lg:col-span-8">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <h2 className="font-display text-base font-bold">Destinations</h2>
                  <p className="text-xs text-muted">Encrypted restic targets (keys root-only)</p>
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => {
                    setDestErr(null);
                    setDestModal(true);
                  }}
                >
                  <Icon name="plus" size={14} /> Add
                </button>
              </div>

              {data.destinations.length === 0 ? (
                <EmptyState icon="storage" illustration="noBackups" title="No destinations">
                  Add a local folder, USB drive, S3 bucket, or SFTP host to store encrypted backups.
                </EmptyState>
              ) : (
                <div className="flex flex-col gap-3">
                  {data.destinations.map((dest) => (
                    <div key={dest.id} className="rounded-2xl border border-line-soft bg-subtle/60 p-3.5">
                      <div className="flex items-start justify-between gap-3">
                        <span className={`flex size-10 flex-none items-center justify-center rounded-xl ${dest.offsite ? "bg-sky text-sky-ink" : "bg-sage text-sage-ink"}`}>
                          <Icon name={dest.kind === "local" ? "hdd" : dest.kind === "sftp" ? "server" : "cloud"} size={18} />
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="text-sm font-semibold text-ink">{dest.name}</span>
                            <span className="chip bg-surface text-body uppercase">{dest.kind}</span>
                            {dest.offsite && <span className="chip bg-teal-soft text-teal">Off-site</span>}
                          </div>
                          <div className="mt-1 truncate font-mono text-xs text-muted" title={dest.target}>
                            {dest.target}
                          </div>
                          <div className="mt-1 text-xs text-muted">
                            Verified:{" "}
                            {dest.lastVerifiedAt
                              ? `${formatWhen(dest.lastVerifiedAt)} (${dest.lastVerifyOk ? "OK" : "Failed"})`
                              : "Never"}
                          </div>
                        </div>
                        <button
                          type="button"
                          className="icon-btn size-8! flex-none text-muted hover:text-rose"
                          aria-label={`Delete ${dest.name}`}
                          onClick={() =>
                            setConfirm({
                              title: `Remove destination “${dest.name}”?`,
                              body: "This removes the destination and any jobs linked to it from Feather OS. Remote repository data is left untouched.",
                              confirmLabel: "Remove destination",
                              danger: true,
                              run: async () => {
                                await api(`/backups/destinations/${dest.id}`, { method: "DELETE" });
                                await load();
                              },
                            })
                          }
                        >
                          <Icon name="trash" size={15} />
                        </button>
                      </div>
                      <div className="mt-3 flex flex-wrap gap-1.5">
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          onClick={() =>
                            setStreamJob({
                              title: `Verify: ${dest.name}`,
                              subtitle: `restic check --read-data-subset=5%`,
                              wsPath: `/backups/destinations/${dest.id}/verify`,
                            })
                          }
                        >
                          Verify
                        </button>
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          onClick={() =>
                            setStreamJob({
                              title: `Restore drill: ${dest.name}`,
                              subtitle: "Isolated test restore into /tmp/feather-restore-drill-*",
                              wsPath: `/backups/destinations/${dest.id}/drill`,
                            })
                          }
                        >
                          Restore drill
                        </button>
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void openSnapshots(dest)}>
                          Snapshots
                        </button>
                      </div>
                    </div>
                  ))}
                  {!data.destinations.some((d) => d.offsite) && (
                    <button
                      type="button"
                      className="hatch flex items-center gap-3 rounded-2xl border border-dashed border-line p-3.5 text-left transition-colors hover:border-muted"
                      onClick={() => {
                        setDestErr(null);
                        setDestModal(true);
                      }}
                    >
                      <span className="flex size-10 flex-none items-center justify-center rounded-xl bg-surface text-muted"><Icon name="plus" size={18} /></span>
                      <span className="min-w-0">
                        <span className="block text-sm font-semibold text-ink">Add an off-site destination</span>
                        <span className="block text-xs text-muted">A copy away from this server protects against fire, theft and drive failure.</span>
                      </span>
                    </button>
                  )}
                </div>
              )}
            </section>
            <section className="card lg:col-span-4">
              <label className="field">App recovery coverage
                <select value={selectedApp} onChange={(event) => setSelectedApp(event.target.value)}>
                  <option value="">Choose an app</option>
                  {stacks.map((stack) => <option key={stack.name} value={stack.name}>{stackTitle(stack)}</option>)}
                </select>
              </label>
              {selectedApp && <RecoveryCoverage stack={selectedApp} />}
            </section>
            </>}

            {view === "activity" && <section className="card flex flex-col gap-4 lg:col-span-12">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h2 className="font-display text-base font-bold">Last 30 days &amp; history</h2>
                  <p className="text-xs text-muted">Daily backup status plus recent verify and restore drills</p>
                </div>
                <div className="flex items-center gap-3 text-xs text-muted">
                  <span className="inline-flex items-center gap-1.5"><span className="size-2.5 rounded-full bg-teal" /> OK</span>
                  <span className="inline-flex items-center gap-1.5"><span className="size-2.5 rounded-full bg-amber" /> Partial</span>
                  <span className="inline-flex items-center gap-1.5"><span className="size-2.5 rounded-full bg-rose" /> Failed</span>
                  <span className="inline-flex items-center gap-1.5"><span className="size-2.5 rounded-full bg-muted/40" /> None</span>
                </div>
              </div>

              <div className="grid grid-cols-15 gap-1.5 sm:grid-cols-30" aria-label="30 day backup history">
                {data.dailyHistory.map((day) => {
                  const color =
                    day.status === "success"
                      ? "bg-teal"
                      : day.status === "partial"
                        ? "bg-amber"
                        : day.status === "failed"
                          ? "bg-rose"
                          : "bg-muted/40";
                  const label = day.dayOffset === 0 ? "Today" : `${day.dayOffset}d ago`;
                  return (
                    <div
                      key={day.dayOffset}
                      title={`${label}: ${day.status}`}
                      className={`h-8 rounded-lg ${color} transition-opacity hover:opacity-80`}
                    />
                  );
                })}
              </div>

              <div className="border-t border-line-soft pt-3">
                <h3 className="text-xs font-semibold tracking-wide text-muted uppercase">Recent activity</h3>
                {data.recentRuns.length === 0 ? (
                  <p className="mt-2 text-sm text-muted">No backup, verification, or restore runs recorded yet.</p>
                ) : (
                  <div className="mt-2 flex flex-col divide-y divide-line-soft">
                    {data.recentRuns.slice(0, 10).map((run) => {
                      const chip = statusChip(run.status);
                      return (
                        <div key={run.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-[13px]">
                          <div className="flex items-center gap-2">
                            <span className="chip bg-slate-soft text-body capitalize">{run.kind}</span>
                            <span className={`chip ${chip.cls}`}>{chip.label}</span>
                            <span className="text-body">{run.summary ?? "—"}</span>
                          </div>
                          <span className="text-xs text-muted">{formatWhen(run.startedAt)}</span>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            </section>}
          </div>
        )
      )}

      {/* Add Destination Modal */}
      <Modal
        open={destModal}
        onClose={() => setDestModal(false)}
        title="Add backup destination"
        subtitle="Repository passphrase is written to a root-only 0600 keyfile on the agent, never stored in SQLite."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setDestModal(false)}>
              Cancel
            </button>
            <button type="submit" form="add-dest-form" className="btn" disabled={destBusy}>
              {destBusy ? "Initializing…" : "Save destination"}
            </button>
          </>
        }
      >
        <form id="add-dest-form" onSubmit={(e) => void handleAddDest(e)} className="flex flex-col gap-3.5">
          <label className="field">
            Name
            <input value={destName} onChange={(e) => setDestName(e.target.value)} placeholder="e.g. Backblaze B2 off-site" required />
          </label>
          <label className="field">
            Type
            <select value={destKind} onChange={(e) => setDestKind(e.target.value)}>
              {Object.entries(KIND_LABELS).map(([k, v]) => (
                <option key={k} value={k}>
                  {v.label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            Target path or URI
            <input
              value={destTarget}
              onChange={(e) => setDestTarget(e.target.value)}
              placeholder={KIND_LABELS[destKind]?.placeholder ?? "/mnt/backup"}
              required
              spellCheck={false}
            />
          </label>
          <label className="field">
            Repository encryption passphrase (min 8 chars)
            <input
              type="password"
              value={destPass}
              onChange={(e) => setDestPass(e.target.value)}
              placeholder="Write this down in a safe place"
              required
              minLength={8}
            />
          </label>
          <label className="flex items-center gap-2.5 text-[13px] text-body">
            <input
              type="checkbox"
              className="size-4 accent-teal"
              checked={destOffsite || ["s3", "sftp", "feather"].includes(destKind)}
              disabled={["s3", "sftp", "feather"].includes(destKind)}
              onChange={(e) => setDestOffsite(e.target.checked)}
            />
            Count as off-site / independent copy (3-2-1 readiness)
          </label>
          {destErr && <Notice tone="error">{destErr}</Notice>}
        </form>
      </Modal>

      {/* New Backup Job Modal */}
      <Modal
        open={jobModal}
        onClose={() => setJobModal(false)}
        title="New backup job"
        subtitle="Select paths to protect, schedule, and retention window."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setJobModal(false)}>
              Cancel
            </button>
            <button type="submit" form="add-job-form" className="btn" disabled={jobBusy || !data?.destinations.length}>
              {jobBusy ? "Saving…" : "Create job"}
            </button>
          </>
        }
      >
        <form id="add-job-form" onSubmit={(e) => void handleAddJob(e)} className="flex flex-col gap-3.5">
          {!data?.destinations.length && (
            <Notice tone="warn">Add at least one backup destination before creating a job.</Notice>
          )}
          <label className="field">
            Job name
            <input value={jobName} onChange={(e) => setJobName(e.target.value)} placeholder="e.g. Nightly AppData & Media" required />
          </label>
          <label className="field">
            Destination
            <select value={jobDestId} onChange={(e) => setJobDestId(Number(e.target.value))} required>
              {data?.destinations.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} ({d.kind})
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            Source paths (one per line, absolute paths)
            <textarea rows={3} value={jobPaths} onChange={(e) => setJobPaths(e.target.value)} spellCheck={false} required />
          </label>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <label className="field">
              Schedule
              <select value={jobSchedule} onChange={(e) => setJobSchedule(e.target.value)}>
                <option value="manual">Manual</option>
                <option value="hourly">Hourly</option>
                <option value="daily">Daily</option>
                <option value="weekly">Weekly</option>
                <option value="monthly">Monthly</option>
              </select>
            </label>
            <label className="field">
              Keep daily
              <input type="number" min={1} max={365} value={keepDaily} onChange={(e) => setKeepDaily(Number(e.target.value))} />
            </label>
            <label className="field">
              Keep weekly
              <input type="number" min={0} max={104} value={keepWeekly} onChange={(e) => setKeepWeekly(Number(e.target.value))} />
            </label>
            <label className="field">
              Keep monthly
              <input type="number" min={0} max={120} value={keepMonthly} onChange={(e) => setKeepMonthly(Number(e.target.value))} />
            </label>
          </div>
          <label className="flex items-center gap-2.5 text-[13px] text-body">
            <input type="checkbox" className="size-4 accent-teal" checked={jobAppAware} onChange={(e) => setJobAppAware(e.target.checked)} />
            App-aware mode (quiesce/snapshot databases before transfer when supported)
          </label>
          {jobErr && <Notice tone="error">{jobErr}</Notice>}
        </form>
      </Modal>

      {/* Snapshots & Restore Modal */}
      <Modal
        open={snapDest !== null}
        onClose={() => setSnapDest(null)}
        width={680}
        title={snapDest ? `Snapshots · ${snapDest.name}` : "Snapshots"}
        subtitle={snapDest?.target}
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setSnapDest(null)}>
              Close
            </button>
            {snapDest && restoreSnapId && (
              <button
                type="button"
                className="btn"
                disabled={!restoreTargetDir.trim()}
                onClick={() => {
                  const dest = snapDest;
                  const sid = restoreSnapId;
                  const tgt = restoreTargetDir.trim();
                  setSnapDest(null);
                  setStreamJob({
                    title: `Restore ${sid} from ${dest.name}`,
                    subtitle: `Target: ${tgt}`,
                    wsPath: `/backups/destinations/${dest.id}/restore?snapshot=${encodeURIComponent(sid)}&target=${encodeURIComponent(tgt)}`,
                  });
                }}
              >
                Restore selected snapshot
              </button>
            )}
          </>
        }
      >
        <div className="flex flex-col gap-3.5">
          {snapLoading && (
            <div className="flex items-center gap-2 text-sm text-muted">
              <span className="live-dot" /> Listing restic snapshots…
            </div>
          )}
          {snapErr && <Notice tone="error">{snapErr}</Notice>}
          {!snapLoading && !snapErr && snaps.length === 0 && (
            <Notice tone="info">No snapshots found in this repository yet. Run a backup job first.</Notice>
          )}
          {snaps.length > 0 && (
            <>
              <div className="flex max-h-60 flex-col gap-2 overflow-y-auto">
                {snaps.map((s) => {
                  const selected = restoreSnapId === s.shortId;
                  return (
                    <button
                      key={s.id}
                      type="button"
                      onClick={() => setRestoreSnapId(s.shortId)}
                      className={`flex items-center justify-between rounded-2xl border p-3 text-left transition-colors ${
                        selected ? "border-teal bg-teal-soft/50" : "border-line-soft bg-surface hover:bg-subtle"
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="font-mono text-xs font-bold text-ink">{s.shortId}</span>
                          <span className="text-xs text-muted">{s.hostname}</span>
                        </div>
                        <div className="mt-0.5 truncate font-mono text-xs text-muted">{s.paths.join(", ")}</div>
                      </div>
                      <span className="text-xs text-muted">{s.time}</span>
                    </button>
                  );
                })}
              </div>
              <label className="field">
                New restore folder under /DATA
                <input value={restoreTargetDir} onChange={(e) => setRestoreTargetDir(e.target.value)} spellCheck={false} />
              </label>
              <p className="text-xs text-muted">Restic will verify the restored files. Choose a folder that does not already exist.</p>
            </>
          )}
        </div>
      </Modal>

      {/* Encrypted Recovery Bundle Modal */}
      <Modal
        open={bundleModal}
        onClose={() => setBundleModal(false)}
        width={620}
        title="Feather Recovery Bundle"
        subtitle="Portable Argon2id + AES-256-GCM encrypted backup of settings, shares, proxy routes, and destinations."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setBundleModal(false)}>
              Close
            </button>
            {bundleTab === "export" ? (
              <button type="submit" form="bundle-export-form" className="btn" disabled={bundleBusy}>
                {bundleBusy ? "Encrypting…" : "Export encrypted bundle"}
              </button>
            ) : (
              <button type="submit" form="bundle-inspect-form" className="btn" disabled={bundleBusy}>
                {bundleBusy ? "Decrypting…" : "Verify & decrypt"}
              </button>
            )}
          </>
        }
      >
        <div className="flex flex-col gap-4">
          <div className="flex gap-1.5 rounded-full bg-subtle p-1">
            <button
              type="button"
              onClick={() => {
                setBundleTab("export");
                setBundleErr(null);
              }}
              className={`flex-1 rounded-full py-1.5 text-xs font-semibold transition-colors ${
                bundleTab === "export" ? "bg-ink text-white" : "text-body hover:text-ink"
              }`}
            >
              Export bundle
            </button>
            <button
              type="button"
              onClick={() => {
                setBundleTab("inspect");
                setBundleErr(null);
              }}
              className={`flex-1 rounded-full py-1.5 text-xs font-semibold transition-colors ${
                bundleTab === "inspect" ? "bg-ink text-white" : "text-body hover:text-ink"
              }`}
            >
              Verify / decrypt bundle
            </button>
          </div>

          {bundleTab === "export" ? (
            <form id="bundle-export-form" onSubmit={(e) => void handleExportBundle(e)} className="flex flex-col gap-3">
              <Notice tone="info">
                Your passphrase is never saved on the server. Without it, the exported bundle cannot be decrypted.
              </Notice>
              <label className="field">
                Passphrase (min 10 characters)
                <input
                  type="password"
                  value={bundlePass}
                  onChange={(e) => setBundlePass(e.target.value)}
                  minLength={10}
                  required
                />
              </label>
              <label className="field">
                Confirm passphrase
                <input
                  type="password"
                  value={bundlePassConfirm}
                  onChange={(e) => setBundlePassConfirm(e.target.value)}
                  minLength={10}
                  required
                />
              </label>
              {bundleErr && <Notice tone="error">{bundleErr}</Notice>}
            </form>
          ) : (
            <form id="bundle-inspect-form" onSubmit={(e) => void handleInspectBundle(e)} className="flex flex-col gap-3">
              <label className="field">
                Encrypted bundle JSON (paste contents of feather-recovery-bundle.json)
                <textarea
                  rows={5}
                  value={bundleJsonText}
                  onChange={(e) => setBundleJsonText(e.target.value)}
                  placeholder='{"format":"feather-recovery-bundle","version":1,...}'
                  spellCheck={false}
                  required
                />
              </label>
              <label className="field">
                Passphrase
                <input type="password" value={bundlePass} onChange={(e) => setBundlePass(e.target.value)} required />
              </label>
              {bundleErr && <Notice tone="error">{bundleErr}</Notice>}
              {bundleInspectResult && (
                <div className="flex flex-col gap-1.5">
                  <Notice tone="ok">Bundle decrypted and authenticated successfully.</Notice>
                  <pre className="max-h-56 overflow-auto rounded-2xl bg-[#1B1D22] p-3.5 font-mono text-xs text-[#D5D7DC]">
                    {bundleInspectResult}
                  </pre>
                </div>
              )}
            </form>
          )}
        </div>
      </Modal>

      <BuddyCard />

      <BackupStreamModal job={streamJob} onClose={() => setStreamJob(null)} onFinished={() => void load()} />
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

import { useEffect, useRef, useState, type ChangeEvent, type FormEvent } from "react";
import { HelpButton } from "../../components/HelpGuide";
import { Icon } from "../../components/icons";
import { toast } from "../../components/Toast";
import { Notice, OutputConsole, type ConfirmRequest } from "../../components/ui";
import { api, errorMessage } from "../../lib/api";
import { formatBytes } from "../../lib/format";
import { openSocket } from "../../lib/socket";
import type { RunEvent } from "../../lib/types";

interface CloudRelease {
  version: string;
  channel: string;
  publishedAt: string | null;
  notes: string;
  assetName: string;
  assetUrl: string;
  assetSize: number | null;
  sha256: string | null;
  sha256Url: string | null;
  htmlUrl: string | null;
}

interface CloudUpdateConfig {
  sourceType: "github" | "manifest";
  githubRepo: string;
  manifestUrl: string;
  channel: "stable" | "beta";
  autoCheck: boolean;
}

interface CloudCheckResult {
  checkedAt: number;
  currentVersion: string;
  updateAvailable: boolean;
  latest: CloudRelease | null;
  message: string | null;
}

interface RollbackMeta {
  version: string;
  savedAt: number;
  binaries: string[];
}

interface LastUpdateRecord {
  status: string;
  fromVersion: string;
  toVersion: string;
  timestamp: number;
  message: string;
}

interface SelfUpdateHostStatus {
  supported: boolean;
  arch: string;
  binDir: string;
  installedDaemonVersion: string | null;
  installedAgentVersion: string | null;
  rollbackAvailable: boolean;
  rollback: RollbackMeta | null;
  lastUpdate: LastUpdateRecord | null;
  note: string | null;
}

interface CloudUpdateOverview {
  currentVersion: string;
  arch: string;
  config: CloudUpdateConfig;
  host: SelfUpdateHostStatus;
  lastCheck: CloudCheckResult | null;
}

export function CloudUpdateCard({ onConfirm }: { onConfirm: (c: ConfirmRequest) => void }) {
  const [data, setData] = useState<CloudUpdateOverview | null>(null);
  const [sourceType, setSourceType] = useState<"github" | "manifest">("github");
  const [githubRepo, setGithubRepo] = useState("");
  const [manifestUrl, setManifestUrl] = useState("");
  const [channel, setChannel] = useState<"stable" | "beta">("stable");

  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [running, setRunning] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const [uploading, setUploading] = useState(false);

  const [showAdvanced, setShowAdvanced] = useState(false);
  const [manualUrl, setManualUrl] = useState("");
  const [manualSha, setManualSha] = useState("");
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const pollTimerRef = useRef<number | null>(null);

  const load = () => {
    void api<CloudUpdateOverview>("/system/cloud-update").then(
      (res) => {
        setData(res);
        setSourceType(res.config.sourceType);
        setGithubRepo(res.config.githubRepo);
        setManifestUrl(res.config.manifestUrl);
        setChannel(res.config.channel);
        if (!res.config.githubRepo && !res.config.manifestUrl) {
          setShowAdvanced(true);
        }
      },
      (e) => setMsg({ ok: false, text: errorMessage(e) }),
    );
  };

  useEffect(() => {
    load();
    return () => {
      if (pollTimerRef.current !== null) window.clearInterval(pollTimerRef.current);
    };
  }, []);

  function startReconnectPoll(expectedRestartText: string) {
    setReconnecting(true);
    setMsg({ ok: true, text: expectedRestartText });
    let attempts = 0;
    if (pollTimerRef.current !== null) window.clearInterval(pollTimerRef.current);
    pollTimerRef.current = window.setInterval(async () => {
      attempts += 1;
      if (attempts < 2) return; // give systemd 3s to stop old process before probing
      try {
        const res = await fetch("/api/v1/health", { cache: "no-store", credentials: "same-origin" });
        if (res.ok) {
          if (pollTimerRef.current !== null) window.clearInterval(pollTimerRef.current);
          pollTimerRef.current = null;
          window.location.reload();
        }
      } catch {
        // Server is restarting; keep polling
      }
      if (attempts >= 40) {
        if (pollTimerRef.current !== null) window.clearInterval(pollTimerRef.current);
        pollTimerRef.current = null;
        setReconnecting(false);
        setMsg({
          ok: false,
          text: "Server took longer than expected to respond. Refresh the page to check status (auto-rollback protects against failed boots).",
        });
      }
    }, 1500);
  }

  async function saveConfig(next?: Partial<CloudUpdateConfig>) {
    setSaving(true);
    setMsg(null);
    const payload: CloudUpdateConfig = {
      sourceType: next?.sourceType ?? sourceType,
      githubRepo: next?.githubRepo ?? githubRepo,
      manifestUrl: next?.manifestUrl ?? manifestUrl,
      channel: next?.channel ?? channel,
      autoCheck: data?.config.autoCheck ?? true,
    };
    try {
      const saved = await api<CloudUpdateConfig>("/system/cloud-update/config", {
        method: "PUT",
        body: payload,
      });
      setData((prev) => (prev ? { ...prev, config: saved } : prev));
      setSourceType(saved.sourceType);
      setGithubRepo(saved.githubRepo);
      setManifestUrl(saved.manifestUrl);
      setChannel(saved.channel);
      setMsg({ ok: true, text: "Cloud update source saved." });
      toast.ok("Cloud update source saved");
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    } finally {
      setSaving(false);
    }
  }

  async function checkUpdates() {
    setChecking(true);
    setMsg(null);
    try {
      const check = await api<CloudCheckResult>("/system/cloud-update/check", { method: "POST" });
      setData((prev) => (prev ? { ...prev, lastCheck: check } : prev));
      if (check.message) {
        setMsg({ ok: true, text: check.message });
      }
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    } finally {
      setChecking(false);
    }
  }

  function runSocketUpdate(wsPath: string, successText: string) {
    setRunning(true);
    setLines([]);
    setMsg(null);
    let sawSuccess = false;
    const ws = openSocket(wsPath);
    ws.onmessage = (ev) => {
      const parsed = JSON.parse(ev.data as string) as RunEvent;
      if (parsed.type === "line") {
        setLines((prev) => [
          ...prev.slice(-1500),
          { stream: parsed.stream === "stderr" ? "stdout" : parsed.stream, text: parsed.text },
        ]);
      } else if (parsed.type === "done") {
        if (parsed.code === 0) {
          sawSuccess = true;
          startReconnectPoll(successText);
        } else {
          setMsg({
            ok: false,
            text: `Update exited with code ${parsed.code}. Current Feather OS installation is untouched.`,
          });
        }
      } else if (parsed.type === "error") {
        setMsg({ ok: false, text: parsed.message });
      }
    };
    ws.onclose = () => {
      setRunning(false);
      if (!sawSuccess && !reconnecting) {
        load();
      }
    };
  }

  function installCloudRelease() {
    const latest = data?.lastCheck?.latest;
    if (!latest) return;
    onConfirm({
      title: `Install Feather OS v${latest.version}?`,
      body: "Downloads the verified release bundle, updates the Web UI, daemon, agent, and CLI atomically, and restarts Feather OS (~3 seconds). Your database, settings, files, and Docker apps stay untouched, and automatic health-check rollback is active.",
      confirmLabel: `Install v${latest.version}`,
      run: async () => {
        runSocketUpdate(
          "/system/cloud-update/apply?source=cloud",
          `Feather OS v${latest.version} installed. Restarting and reconnecting automatically…`,
        );
      },
    });
  }

  function installManualUrl(e: FormEvent) {
    e.preventDefault();
    if (!manualUrl.trim()) return;
    const params = new URLSearchParams({
      source: "url",
      url: manualUrl.trim(),
    });
    if (manualSha.trim()) params.set("sha256", manualSha.trim());
    onConfirm({
      title: "Install Feather OS from URL?",
      body: `Downloads ${manualUrl.trim()} and updates Feather OS atomically with automatic rollback protection. Your data and Docker containers remain untouched.`,
      confirmLabel: "Download & install",
      run: async () => {
        runSocketUpdate(
          `/system/cloud-update/apply?${params.toString()}`,
          "Update installed. Restarting Feather OS and reconnecting automatically…",
        );
      },
    });
  }

  async function onUploadFile(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    if (!file.name.endsWith(".tar.gz")) {
      setMsg({ ok: false, text: "Please choose a Feather OS `.tar.gz` update package." });
      return;
    }
    setUploading(true);
    setMsg(null);
    try {
      const res = await fetch("/api/v1/system/cloud-update/upload", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      if (!res.ok) {
        const text = await res.text();
        throw new Error(text || `Upload failed (HTTP ${res.status})`);
      }
      const uploaded = (await res.json()) as { archivePath: string; sha256: string; size: number };
      const params = new URLSearchParams({
        source: "archive",
        archive: uploaded.archivePath,
        sha256: uploaded.sha256,
      });
      runSocketUpdate(
        `/system/cloud-update/apply?${params.toString()}`,
        `Uploaded package (${formatBytes(uploaded.size)}) installed. Restarting and reconnecting…`,
      );
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    } finally {
      setUploading(false);
    }
  }

  function triggerRollback() {
    const rbVer = data?.host.rollback?.version ?? "previous";
    onConfirm({
      title: `Roll back Feather OS to v${rbVer}?`,
      body: "Restores the previous working Web UI, daemon, agent, and CLI binaries atomically and restarts Feather OS (~3 seconds). Your files and containers stay untouched.",
      confirmLabel: `Roll back to v${rbVer}`,
      run: async () => {
        runSocketUpdate(
          "/system/cloud-update/rollback",
          `Rolled back to Feather OS v${rbVer}. Restarting and reconnecting automatically…`,
        );
      },
    });
  }

  const latest = data?.lastCheck?.latest;
  const updateAvailable = Boolean(data?.lastCheck?.updateAvailable && latest);
  const configured =
    (sourceType === "github" && githubRepo.trim().length > 0) ||
    (sourceType === "manifest" && manifestUrl.trim().length > 0);

  return (
    <section className="flex flex-col gap-4 rounded-[28px] bg-panel p-5 text-white">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 max-w-2xl">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="font-display text-lg font-bold">Feather OS cloud update</h2>
            <HelpButton topic="cloudUpdate" size="sm" />
          </div>
          <p className="mt-1 text-sm text-white/60">
            Updates the web UI and server binaries in place with SHA-256 verification and automatic health-check rollback.
          </p>
        </div>
        {data && (
          <span className="chip bg-white/10 font-mono text-[11px] text-white/80">
            v{data.currentVersion} · linux/{data.arch}
          </span>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg seg-dark" role="group" aria-label="Cloud release channel">
            {(["stable", "beta"] as const).map((ch) => (
              <button
                key={ch}
                type="button"
                aria-pressed={channel === ch}
                disabled={saving || running}
                onClick={() => {
                  setChannel(ch);
                  if (configured) void saveConfig({ channel: ch });
                }}
                className="capitalize"
              >
                {ch}
              </button>
            ))}
          </div>
          <button
            type="button"
            className="btn bg-white! text-[#171716]! hover:bg-white/90!"
            disabled={checking || running || reconnecting || !configured}
            onClick={() => void checkUpdates()}
          >
            <Icon name="restart" size={16} className={checking ? "ic-spin" : "ic-spin-hover"} />
            {checking ? "Checking…" : "Check now"}
          </button>
          <span className="text-xs text-white/55">
            {data?.lastCheck?.checkedAt ? `Last checked ${new Date(data.lastCheck.checkedAt * 1000).toLocaleString()}` : "Not checked yet"}
          </span>
        </div>
        {data?.host.rollbackAvailable && data.host.rollback && (
          <button
            type="button"
            className="text-sm font-semibold underline underline-offset-4 hover:text-white/80 disabled:opacity-50"
            disabled={running || reconnecting}
            onClick={triggerRollback}
          >
            Roll back to v{data.host.rollback.version}
          </button>
        )}
      </div>

      {msg && <Notice tone={msg.ok ? "ok" : "error"}>{msg.text}</Notice>}

      {reconnecting && (
        <div className="flex items-center gap-3 rounded-2xl border border-teal/25 bg-teal-soft px-4 py-3 text-sm text-teal">
          <span className="inline-block size-2.5 animate-pulse rounded-full bg-teal" />
          <span>Restarting Feather OS… waiting for the updated server to come back online and refreshing automatically.</span>
        </div>
      )}

      {data?.host.lastUpdate && !reconnecting && (
        <div
          className={`flex flex-wrap items-center justify-between gap-2 rounded-2xl px-3.5 py-2.5 text-xs ${
            data.host.lastUpdate.status === "ok"
              ? "bg-green-soft text-green-ink"
              : "bg-amber-soft text-amber-ink"
          }`}
        >
          <span>
            <strong>Last update:</strong> {data.host.lastUpdate.message}
          </span>
          <span className="font-mono opacity-80">
            {new Date(data.host.lastUpdate.timestamp * 1000).toLocaleString()}
          </span>
        </div>
      )}

      {data && !data.host.supported && data.host.note && (
        <div className="rounded-2xl bg-white/[0.06] p-3.5 text-xs text-white/65">{data.host.note}</div>
      )}

      {/* Available update highlight card */}
      {updateAvailable && latest && (
        <div className="flex flex-col gap-3 rounded-2xl bg-surface p-4 text-ink">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-display text-sm font-bold text-ink">
                  Feather OS v{latest.version} ready to install
                </span>
                {latest.sha256 && (
                  <span className="chip bg-surface text-teal">
                    <Icon name="shield" size={12} /> SHA-256 verified
                  </span>
                )}
                {latest.assetSize != null && (
                  <span className="chip bg-surface text-muted">{formatBytes(latest.assetSize)}</span>
                )}
              </div>
              <p className="mt-0.5 text-xs text-muted">
                {latest.publishedAt ? `Published ${new Date(latest.publishedAt).toLocaleString()} · ` : ""}
                Zero reinstall — keeps all Docker apps, files, and settings running
              </p>
            </div>
            <button
              type="button"
              className="btn btn-sm"
              disabled={running || reconnecting || !data?.host.supported}
              onClick={installCloudRelease}
            >
              <Icon name="download" size={15} />
              {running ? "Updating…" : `Install v${latest.version}`}
            </button>
          </div>
          {latest.notes.trim() && (
            <pre className="max-h-36 overflow-auto whitespace-pre-wrap rounded-xl bg-white/80 p-3 font-sans text-xs text-body">
              {latest.notes.trim()}
            </pre>
          )}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2 border-t border-dashed border-white/15 pt-4 text-xs">
        <span className="chip bg-white/10 text-white/80">
          {data?.config.sourceType === "manifest"
            ? "Source · custom manifest"
            : data?.config.githubRepo
              ? `Source · github:${data.config.githubRepo}`
              : "Source · not configured"}
        </span>
        <button
          type="button"
          className="chip bg-white/10 text-white/80 transition-colors hover:bg-white/20 hover:text-white"
          aria-expanded={showAdvanced}
          onClick={() => setShowAdvanced((v) => !v)}
        >
          {showAdvanced ? "Hide source & manual install" : "Change source · manual .tar.gz install"}
          <Icon name="chevronDown" size={13} className={`transition-transform ${showAdvanced ? "rotate-180" : ""}`} />
        </button>
      </div>

      {/* Source configuration + Direct URL + Local Package Upload */}
      {showAdvanced && (
        <div className="flex flex-col gap-4 rounded-2xl bg-surface p-4 text-ink">
          <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-xs font-semibold text-ink">Cloud update feed</div>
              <div className="seg" role="group" aria-label="Update source type">
                <button
                  type="button"
                  aria-pressed={sourceType === "github"}
                  onClick={() => setSourceType("github")}
                >
                  GitHub Releases
                </button>
                <button
                  type="button"
                  aria-pressed={sourceType === "manifest"}
                  onClick={() => setSourceType("manifest")}
                >
                  Custom Manifest URL
                </button>
              </div>
            </div>

            <form
              onSubmit={(e) => {
                e.preventDefault();
                void saveConfig();
              }}
              className="flex flex-wrap items-end gap-2.5"
            >
              {sourceType === "github" ? (
                <label className="field min-w-[240px] flex-1">
                  <span>GitHub repository (`owner/repo`)</span>
                  <input
                    type="text"
                    className="font-mono text-xs"
                    value={githubRepo}
                    onChange={(e) => setGithubRepo(e.target.value)}
                    placeholder="yourname/feather-os"
                  />
                </label>
              ) : (
                <label className="field min-w-[260px] flex-1">
                  <span>Manifest JSON URL (`https://.../manifest.json`)</span>
                  <input
                    type="url"
                    className="font-mono text-xs"
                    value={manifestUrl}
                    onChange={(e) => setManifestUrl(e.target.value)}
                    placeholder="https://updates.example.com/feather/manifest.json"
                  />
                </label>
              )}
              <button type="submit" className="btn btn-sm h-[46px]!" disabled={saving || running} aria-busy={saving}>
                {saving ? "Saving…" : "Save source"}
              </button>
            </form>
          </div>

          <div className="border-t border-line-soft pt-3">
            <div className="mb-2 text-xs font-semibold text-ink">Manual package install (URL or upload)</div>
            <form onSubmit={installManualUrl} className="flex flex-wrap items-end gap-2.5">
              <label className="field min-w-[240px] flex-[2]">
                <span>Direct `.tar.gz` package URL</span>
                <input
                  type="url"
                  className="font-mono text-xs"
                  value={manualUrl}
                  onChange={(e) => setManualUrl(e.target.value)}
                  placeholder="https://.../feather-os-v0.2.0-linux-amd64.tar.gz"
                />
              </label>
              <label className="field min-w-[180px] flex-1">
                <span>SHA-256 (optional)</span>
                <input
                  type="text"
                  className="font-mono text-xs"
                  value={manualSha}
                  onChange={(e) => setManualSha(e.target.value)}
                  placeholder="64-hex digest"
                />
              </label>
              <button
                type="submit"
                className="btn btn-secondary btn-sm h-[46px]!"
                disabled={running || reconnecting || !manualUrl.trim()}
              >
                Install URL
              </button>
              <input
                ref={fileInputRef}
                type="file"
                accept=".tar.gz,application/gzip"
                className="hidden"
                onChange={(e) => void onUploadFile(e)}
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm h-[46px]!"
                disabled={running || uploading || reconnecting}
                onClick={() => fileInputRef.current?.click()}
              >
                <Icon name="upload" size={15} />
                {uploading ? "Uploading…" : "Upload .tar.gz"}
              </button>
            </form>
          </div>
        </div>
      )}

      {(running || lines.length > 0) && <OutputConsole lines={lines} height={210} />}
    </section>
  );
}

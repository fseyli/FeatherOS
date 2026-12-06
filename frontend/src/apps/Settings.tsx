import { ClipboardCard, LegacyPanel } from "./settings/FamilyPanels";
import { PhoneApprovalCard } from "./settings/PhoneApprovalCard";
import { HardwareReport } from "./ServerReports";
import { UserAvatar } from "../components/UserAvatar";
import { useProfile } from "../store/profile";
import { motion } from "framer-motion";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { useRouteParam } from "../lib/router";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { ConfirmDialog, Notice, OutputConsole, type ConfirmRequest } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { formatBytes, formatUptime } from "../lib/format";
import { FEATHER_SPRING } from "../lib/motion";
import { openSocket } from "../lib/socket";
import type { RunEvent } from "../lib/types";
import { useAuth } from "../store/auth";
import { useTelemetry } from "../store/telemetry";
import {
  AuditLogPanel,
  CompanionDevicesCard,
  FirewallExposurePanel,
  PowerProfilePanel,
  SecurityPanel,
  UsersPanel,
} from "./settings/SecurityPanels";
import { AbUpdatesPanel, RecoveryRescuePanel } from "./settings/UpdatesRecoveryPanels";
import { CloudUpdateCard } from "./settings/CloudUpdateCard";
import { MediaEnginePanel } from "./settings/MediaEnginePanel";
import { BlueprintsPanel, FlowPanel, MeshPanel, MigrationPanel } from "./settings/PlatformPanels";
import { EnergyMaintenancePanel, HaLabAiPanel, TripwiresTieringPanel } from "./settings/Phase5Panels";

type Section = "legacy" | "media" | "general" | "users" | "security" | "firewall" | "power" | "recovery" | "flow" | "mesh" | "blueprints" | "migration" | "energy" | "tripwires" | "halab" | "audit";

/** Profile picture: upload, change or remove. Shown in the top bar and the apps. */
function ProfileCard() {
  const user = useAuth((s) => s.user);
  const { upload, remove, avatarVersion } = useProfile();
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const pick = async (file: File | undefined) => {
    if (!file) return;
    setBusy(true);
    setMessage(null);
    try {
      await upload(file);
      setMessage({ ok: true, text: "Profile picture updated." });
    } catch (err) {
      setMessage({ ok: false, text: errorMessage(err) });
    } finally {
      setBusy(false);
      if (input.current) input.current.value = "";
    }
  };
  return (
    <section className="card">
      <div className="flex flex-wrap items-center gap-5">
        <button type="button" className="group relative rounded-full" onClick={() => input.current?.click()} aria-label="Change profile picture">
          <UserAvatar size={84} />
          <span className="absolute inset-0 flex items-center justify-center rounded-full bg-black/45 text-white opacity-0 transition-opacity group-hover:opacity-100">
            <Icon name="upload" size={20} />
          </span>
        </button>
        <div className="min-w-0 flex-1">
          <h2 className="text-[18px] font-semibold tracking-[-0.01em]">{user?.username}</h2>
          <p className="text-[13px] text-muted">{user?.role === "admin" ? "Administrator" : user?.role === "viewer" ? "Viewer" : "Member"} · your picture shows in the top bar and in the Windows and Android apps.</p>
          <div className="mt-3 flex flex-wrap items-center gap-2.5">
            <button type="button" className="btn btn-sm" disabled={busy} aria-busy={busy} onClick={() => input.current?.click()}>
              <Icon name="upload" size={15} /> {busy ? "Saving…" : avatarVersion ? "Change picture" : "Add a picture"}
            </button>
            {avatarVersion > 0 && (
              <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void remove().then(() => setMessage({ ok: true, text: "Picture removed." }))}>
                Remove
              </button>
            )}
            {message && <span role="status" className={`text-[13px] ${message.ok ? "text-green-ink" : "text-rose"}`}>{message.text}</span>}
          </div>
        </div>
        <input ref={input} type="file" accept="image/jpeg,image/png,image/webp,image/gif" hidden onChange={(e) => void pick(e.target.files?.[0])} />
      </div>
    </section>
  );
}

function PasswordCard() {
  const changePassword = useAuth((s) => s.changePassword);
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (next !== confirm) {
      setMessage({ ok: false, text: "The new passwords do not match." });
      return;
    }
    setBusy(true);
    setMessage(null);
    try {
      await changePassword(current, next);
      setCurrent("");
      setNext("");
      setConfirm("");
      setMessage({ ok: true, text: "Password changed. Other devices have been signed out." });
    } catch (err) {
      setMessage({ ok: false, text: errorMessage(err) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card">
      <div className="flex items-center gap-3">
        <span className="flex size-9 items-center justify-center rounded-xl bg-ink text-white">
          <Icon name="lock" size={18} />
        </span>
        <div>
          <h2 className="font-display text-base font-bold">Password</h2>
          <p className="text-xs text-muted">Changing it signs out every other session</p>
        </div>
      </div>
      <form onSubmit={submit} className="mt-5 grid gap-4 sm:grid-cols-2">
        <label className="field sm:col-span-2">
          Current password
          <input type="password" autoComplete="current-password" required value={current} onChange={(e) => setCurrent(e.target.value)} />
        </label>
        <label className="field">
          New password
          <input type="password" autoComplete="new-password" minLength={8} required value={next} onChange={(e) => setNext(e.target.value)} />
        </label>
        <label className="field">
          Confirm new password
          <input type="password" autoComplete="new-password" minLength={8} required value={confirm} onChange={(e) => setConfirm(e.target.value)} />
        </label>
        <div className="flex flex-wrap items-center gap-3 sm:col-span-2">
          <button type="submit" className="btn btn-sm" disabled={busy} aria-busy={busy}>
            {busy ? "Saving…" : "Change password"}
          </button>
          {message && (
            <p role="status" className={`text-[13px] ${message.ok ? "text-green-ink" : "text-rose"}`}>
              {message.text}
            </p>
          )}
        </div>
      </form>
    </section>
  );
}

interface UpdateInfo {
  packages: { name: string; from: string | null; to: string; security: boolean }[];
  lastRefresh: number | null;
  rebootRequired: boolean;
  version: string;
}

function UpdatesCard({ onConfirm }: { onConfirm: (c: ConfirmRequest) => void }) {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [running, setRunning] = useState<"refresh" | "upgrade" | null>(null);
  const [lines, setLines] = useState<{ stream: string; text: string }[]>([]);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);

  const load = () => api<UpdateInfo>("/system/updates").then(setInfo, (e: unknown) => setError(errorMessage(e)));
  useEffect(() => {
    void load();
  }, []);

  const run = (action: "refresh" | "upgrade") => {
    setRunning(action);
    setLines([]);
    setResult(null);
    const ws = openSocket(`/system/updates/run?action=${action}`);
    ws.onmessage = (e) => {
      const ev = JSON.parse(e.data as string) as RunEvent;
      if (ev.type === "line") setLines((prev) => [...prev.slice(-2000), { stream: ev.stream === "stderr" ? "stdout" : ev.stream, text: ev.text }]);
      if (ev.type === "done")
        setResult({
          ok: ev.code === 0,
          text:
            ev.code === 0
              ? action === "refresh"
                ? "Package lists refreshed."
                : "Everything is up to date."
              : `apt-get exited with code ${ev.code}`,
        });
      if (ev.type === "error") setResult({ ok: false, text: ev.message });
    };
    ws.onclose = () => {
      setRunning(null);
      void load();
    };
  };

  const security = info?.packages.filter((p) => p.security).length ?? 0;
  return (
    <section className="card">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="flex size-9 items-center justify-center rounded-xl bg-amber-soft text-amber-ink">
            <Icon name="download" size={18} />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">System updates</h2>
              <HelpButton topic="aptUpdates" size="sm" />
            </div>
            <p className="text-xs text-muted">
              Feather OS {info?.version ?? ""} · checked {info?.lastRefresh ? new Date(info.lastRefresh * 1000).toLocaleString() : "never"}
            </p>
          </div>
        </div>
        <div className="flex gap-2">
          <button type="button" className="btn btn-secondary btn-sm" disabled={running !== null} onClick={() => run("refresh")}>
            {running === "refresh" ? "Checking…" : "Check now"}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={running !== null || !info || info.packages.length === 0}
            onClick={() =>
              onConfirm({
                title: `Install ${info?.packages.length ?? 0} updates?`,
                body: "Packages are downloaded and installed now. Apps keep running; some services restart briefly.",
                confirmLabel: "Install updates",
                run: async () => run("upgrade"),
              })
            }
          >
            {running === "upgrade" ? "Installing…" : "Install updates"}
          </button>
        </div>
      </div>
      {error && <div className="mt-3"><Notice tone="warn">{error}</Notice></div>}
      {info && (
        <div className="mt-4 flex flex-wrap gap-2">
          <span className={`chip ${info.packages.length ? "bg-amber-soft text-amber-ink" : "bg-green-soft text-green-ink"}`}>
            {info.packages.length ? `${info.packages.length} updates available` : "Up to date"}
          </span>
          {security > 0 && <span className="chip bg-rose-soft text-rose">{security} security</span>}
          {info.rebootRequired && <span className="chip bg-blue-soft text-blue">Restart required</span>}
        </div>
      )}
      {info && info.packages.length > 0 && !running && lines.length === 0 && (
        <ul className="mt-3 max-h-48 overflow-auto rounded-2xl bg-subtle p-3 font-mono text-xs">
          {info.packages.map((p) => (
            <li key={p.name} className="flex justify-between gap-3 py-0.5">
              <span className={p.security ? "font-semibold text-rose" : ""}>{p.name}</span>
              <span className="text-muted">{p.to}</span>
            </li>
          ))}
        </ul>
      )}
      {(running || lines.length > 0) && (
        <div className="mt-3 flex flex-col gap-2">
          {result && <Notice tone={result.ok ? "ok" : "error"}>{result.text}</Notice>}
          <OutputConsole lines={lines} height={240} />
        </div>
      )}
    </section>
  );
}

function PowerCard({ onConfirm }: { onConfirm: (c: ConfirmRequest) => void }) {
  const [done, setDone] = useState<string | null>(null);
  const act = (action: "reboot" | "shutdown") =>
    onConfirm({
      title: action === "reboot" ? "Restart the server?" : "Shut down the server?",
      body:
        action === "reboot"
          ? "Apps and shares are unavailable for a minute or two while the server restarts."
          : "Everything stops. You will need physical access (or Wake-on-LAN) to turn it back on.",
      confirmLabel: action === "reboot" ? "Restart" : "Shut down",
      danger: true,
      run: () =>
        api("/system/power", { body: { action } }).then(() =>
          setDone(
            action === "reboot"
              ? "Restarting… this page reconnects by itself."
              : "Shutting down. You can close this tab.",
          ),
        ),
    });
  return (
    <section className="card">
      <div className="flex items-center gap-3">
        <span className="flex size-9 items-center justify-center rounded-xl bg-rose-soft text-rose">
          <Icon name="power" size={18} />
        </span>
        <h2 className="font-display text-base font-bold">Power controls</h2>
      </div>
      <div className="mt-4 flex flex-wrap gap-2">
        <button type="button" className="btn btn-secondary btn-sm" onClick={() => act("reboot")}>
          <Icon name="restart" size={16} /> Restart
        </button>
        <button type="button" className="btn btn-secondary btn-sm text-rose" onClick={() => act("shutdown")}>
          <Icon name="power" size={16} /> Shut down
        </button>
      </div>
      {done && <div className="mt-3"><Notice tone="info">{done}</Notice></div>}
    </section>
  );
}

function AboutTile({ label, value, mono }: { label: string; value: string; mono?: boolean }) {
  return (
    <div className="min-w-0 rounded-2xl bg-subtle px-4 py-3.5">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className={`mt-1 text-sm font-semibold text-ink ${mono ? "truncate font-mono" : "line-clamp-2"}`} title={value}>
        {value}
      </dd>
    </div>
  );
}

export function Settings() {
  const user = useAuth((s) => s.user);
  const logout = useAuth((s) => s.logout);
  const snapshot = useTelemetry((s) => s.snapshot);
  const host = snapshot?.host;
  const isAdmin = user?.role === "admin";
  const param = useRouteParam();
  const [section, setSection] = useState<Section>(param === "account" ? "security" : "general");
  useEffect(() => {
    if (param === "account") setSection("security");
  }, [param]);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);

  const navGroups: { title: string; items: { id: Section; label: string; icon: IconName; adminOnly?: boolean }[] }[] = [
    {
      title: "General",
      items: [
        { id: "general", label: "General & updates", icon: "cloudCheck" },
        { id: "power", label: "Power & hardware", icon: "power", adminOnly: true },
        { id: "energy", label: "Energy & Maintenance", icon: "clock", adminOnly: true },
        { id: "recovery", label: "Recovery & Rescue", icon: "restart", adminOnly: true },
        { id: "media", label: "Media engine", icon: "image", adminOnly: true },
      ],
    },
    {
      title: "Security & Access",
      items: [
        { id: "users", label: "Users & access", icon: "user", adminOnly: true },
        { id: "security", label: "Account & 2FA", icon: "user" },
        { id: "legacy", label: "Legacy access", icon: "heart" },
        { id: "firewall", label: "Firewall & exposure", icon: "shield", adminOnly: true },
        { id: "tripwires", label: "Tripwires & Tiering", icon: "key", adminOnly: true },
        { id: "audit", label: "Audit log", icon: "activity", adminOnly: true },
      ],
    },
    {
      title: "Platform & Lab",
      items: [
        { id: "flow", label: "Automation (Flow)", icon: "play", adminOnly: true },
        { id: "mesh", label: "Feather Mesh", icon: "network", adminOnly: true },
        { id: "blueprints", label: "Blueprints", icon: "layers", adminOnly: true },
        { id: "migration", label: "Migration Center", icon: "download", adminOnly: true },
        { id: "halab", label: "HA, Lab & Local AI", icon: "sparkles", adminOnly: true },
      ],
    },
  ];

  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Settings</h1>
            <HelpButton topic="settings" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">
            {host?.hostname ?? location.hostname} · signed in as {user?.username} ({user?.role})
          </p>
        </div>
        <button type="button" className="btn btn-secondary" onClick={() => void logout()}>
          <Icon name="logout" size={18} />
          Sign out
        </button>
      </section>

      <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-[248px_minmax(0,1fr)]">
        <aside className="card flex flex-col gap-3 p-2.5 lg:sticky lg:top-6" aria-label="Settings sections">
          {navGroups.map((group) => {
            const visible = group.items.filter((item) => !item.adminOnly || isAdmin);
            if (visible.length === 0) return null;
            return (
              <div key={group.title} className="flex flex-col gap-0.5">
                <div className="px-2.5 pt-1 pb-1 text-[10.5px] font-bold tracking-wider text-muted uppercase">
                  {group.title}
                </div>
                {visible.map((item) => {
                  const active = section === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => setSection(item.id)}
                      className={`relative flex h-[38px] items-center gap-2.5 rounded-xl px-2.5 text-left text-[13.5px] transition-colors ${
                        active ? "font-semibold text-white" : "font-medium text-body hover:bg-subtle hover:text-ink"
                      }`}
                    >
                      {active && (
                        <motion.span
                          layoutId="settings-nav-active"
                          transition={FEATHER_SPRING}
                          className="absolute inset-0 rounded-xl bg-ink"
                        />
                      )}
                      <Icon name={item.icon} size={17} className="relative" />
                      <span className="relative truncate">{item.label}</span>
                    </button>
                  );
                })}
              </div>
            );
          })}
        </aside>

        <div className="flex min-w-0 flex-col gap-5">
          {section === "general" && (
            <>
              <section className="card">
                <h2 className="font-display text-base font-bold">About this server</h2>
                {host ? (
                  <dl className="mt-4 grid grid-cols-2 gap-2.5 xl:grid-cols-4">
                    <AboutTile label="Hostname" value={host.hostname} mono />
                    <AboutTile label="Operating system" value={host.os} />
                    <AboutTile label="Kernel" value={host.kernel || "—"} mono />
                    <AboutTile label="Processor" value={host.cpuModel || host.arch} />
                    <AboutTile label="Architecture" value={`${host.arch} · ${host.logicalCores} threads`} mono />
                    <AboutTile label="Memory" value={formatBytes(snapshot.memory.total)} />
                    <AboutTile label="Uptime" value={formatUptime(host.uptimeSecs)} />
                    <AboutTile
                      label="Booted"
                      value={new Date(host.bootTime * 1000).toLocaleString(undefined, { month: "short", day: "numeric", year: "numeric", hour: "2-digit", minute: "2-digit" })}
                    />
                  </dl>
                ) : (
                  <p className="mt-4 text-sm text-muted">Waiting for the first telemetry sample…</p>
                )}
              </section>
              {isAdmin && (
                <>
                  <CloudUpdateCard onConfirm={setConfirm} />
                  <div className="grid items-start gap-5 xl:grid-cols-2">
                    <AbUpdatesPanel onConfirm={setConfirm} />
                    <UpdatesCard onConfirm={setConfirm} />
                  </div>
                </>
              )}
            </>
          )}

          {section === "users" && isAdmin && <UsersPanel />}

          {section === "security" && (
            <>
              <ProfileCard />
              <PasswordCard />
              <PhoneApprovalCard />
              <ClipboardCard />
              <SecurityPanel />
              <CompanionDevicesCard />
            </>
          )}

          {section === "legacy" && <LegacyPanel />}

          {section === "firewall" && isAdmin && <FirewallExposurePanel />}

          {section === "power" && isAdmin && (
            <>
              <HardwareReport />
              <PowerProfilePanel />
              <PowerCard onConfirm={setConfirm} />
            </>
          )}

          {section === "recovery" && isAdmin && <RecoveryRescuePanel onConfirm={setConfirm} />}

          {section === "media" && isAdmin && <MediaEnginePanel />}

          {section === "flow" && isAdmin && <FlowPanel />}

          {section === "mesh" && isAdmin && <MeshPanel />}

          {section === "blueprints" && isAdmin && <BlueprintsPanel />}

          {section === "migration" && isAdmin && <MigrationPanel />}

          {section === "energy" && isAdmin && <EnergyMaintenancePanel />}

          {section === "tripwires" && isAdmin && <TripwiresTieringPanel />}

          {section === "halab" && isAdmin && <HaLabAiPanel />}

          {section === "audit" && isAdmin && <AuditLogPanel />}
        </div>
      </div>

      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

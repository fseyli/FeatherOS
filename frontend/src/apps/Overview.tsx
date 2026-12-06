import { AnimatePresence, motion } from "framer-motion";
import { HelpButton } from "../components/HelpGuide";
import { useEffect, useMemo, useRef, useState } from "react";
import { MoonIcon, SunIcon } from "../components/desktop/FloatingNav";
import { Icon, LineIcon, type LineIconName } from "../components/icons";
import { OobeChecklist } from "../components/OobeChecklist";
import { RunDialog, type RunRequest } from "../components/RunDialog";
import { TrustPanel } from "../components/TrustPanel";
import { GrabAndGoCard, InternetCard, ProtectionCard, ReclaimCard, RestartNotice } from "../components/InsightCards";
import { EmptyState, Notice, stateStyle } from "../components/ui";
import { CpuStat, MemoryStat, NetworkStat, StorageStat } from "../components/widgets/StatCards";
import { api } from "../lib/api";
import { formatUptime, greeting } from "../lib/format";
import { FEATHER_SPRING } from "../lib/motion";
import { nativeApps, type NativeApp } from "../lib/nativeApps";
import { href, navigate, type Route } from "../lib/router";
import { appUrl } from "../lib/socket";
import { toggleTheme, useTheme } from "../lib/theme";
import type { Stack } from "../lib/types";
import { useAuth } from "../store/auth";
import { stackTitle, stackWebPort, useStacks } from "../store/stacks";
import { useTelemetry } from "../store/telemetry";

// ---------------------------------------------------------------------------
// Data from the daemon (all real; nothing here is sample data)
// ---------------------------------------------------------------------------

interface TrustItem {
  id: string;
  label: string;
  state: "ok" | "warn" | "critical";
  detail: string;
  route: Route;
}
interface TrustSummary {
  overall: "safe" | "attention" | "critical";
  items: TrustItem[];
}
interface OobeStatus {
  dismissed: boolean;
  completedCount: number;
  totalCount: number;
}
interface SystemEvent {
  id: number;
  ts: number;
  severity: "critical" | "warning" | "info";
  category: string;
  title: string;
  detail: string | null;
}
interface JobItem {
  id: string;
  kind: string;
  title: string;
  state: string;
  createdAt: number;
}

function useOverviewData() {
  const [trust, setTrust] = useState<TrustSummary | null>(null);
  const [oobe, setOobe] = useState<OobeStatus | null>(null);
  const [events, setEvents] = useState<SystemEvent[]>([]);
  const [jobs, setJobs] = useState<JobItem[]>([]);
  const [disks, setDisks] = useState<number | null>(null);

  useEffect(() => {
    const load = () => {
      void api<TrustSummary>("/trust/summary").then(setTrust).catch(() => {});
      void api<{ events: SystemEvent[] }>("/pulse/events").then((d) => setEvents(d.events ?? [])).catch(() => {});
      void api<JobItem[]>("/jobs?limit=8").then((d) => setJobs(Array.isArray(d) ? d : [])).catch(() => {});
    };
    load();
    void api<OobeStatus>("/oobe").then(setOobe).catch(() => {});
    void api<unknown[]>("/storage/disks").then((d) => setDisks(Array.isArray(d) ? d.length : null)).catch(() => {});
    const id = window.setInterval(load, 30_000);
    return () => window.clearInterval(id);
  }, []);

  return { trust, oobe, events, jobs, disks };
}

// ---------------------------------------------------------------------------
// App tiles (W1 §4.6)
// ---------------------------------------------------------------------------

function AppGlyph({ stack, title }: { stack: Stack; title: string }) {
  const [failed, setFailed] = useState(false);
  const src = stack.app.icon;
  useEffect(() => setFailed(false), [src]);
  return (
    // The app's own icon at full tile size (like Gallery, Movies and Music);
    // apps without one get the same black tile with their initial.
    src && !failed ? (
      <img src={src} alt="" loading="lazy" className="size-[58px] flex-none rounded-[18px] object-cover" onError={() => setFailed(true)} />
    ) : (
      <span className="flex size-[58px] flex-none items-center justify-center rounded-[18px] bg-ink text-[23px] font-semibold text-white ring-1 ring-white/10 ring-inset">
        {title.trim().charAt(0).toUpperCase() || "?"}
      </span>
    )
  );
}

function portLabel(stack: Stack): string {
  const port = stackWebPort(stack);
  return port ? `:${port}` : "no port";
}

function AppTile({ stack, index, onRun }: { stack: Stack; index: number; onRun: (r: RunRequest) => void }) {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [menu, setMenu] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const title = stackTitle(stack);
  const port = stackWebPort(stack);
  const running = stack.state === "running" || stack.state === "partial";
  const style = stateStyle(stack.state);

  useEffect(() => {
    if (!menu) return;
    const close = (e: MouseEvent) => !menuRef.current?.contains(e.target as Node) && setMenu(false);
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [menu]);

  const open = () => {
    if (port && running) window.open(appUrl(port, stack.app.scheme, stack.app.path), "_blank", "noopener");
    else navigate("containers", stack.name);
  };
  const run = (action: RunRequest["action"]) => {
    setMenu(false);
    onRun({ stack: stack.name, action, title });
  };

  return (
    <motion.div layout transition={FEATHER_SPRING} className={`group/tile relative animate-enter ${menu ? "z-40" : ""}`} style={{ animationDelay: `${Math.min(0.4, 0.14 + index * 0.03)}s` }}>
      <motion.button
        whileTap={{ scale: 0.97 }}
        type="button"
        onClick={open}
        title={port && running ? `Open ${title}` : `Manage ${title}`}
        className="tile flex min-h-[164px] w-full flex-col items-center justify-center gap-2.5 px-2 pt-[18px] pb-3.5 text-center"
      >
        <span className={`absolute top-3.5 right-3.5 size-[7px] rounded-full ${style.dot}`} aria-label={style.label} title={style.label} />
        <AppGlyph stack={stack} title={title} />
        <span className="mt-1 w-full truncate px-1 text-[14px] font-semibold text-ink">{title}</span>
        <span className="w-full truncate px-1 font-mono text-[11.5px] text-muted">
          {stack.app.category ?? "App"} · {portLabel(stack)}
        </span>
      </motion.button>
      <div ref={menuRef} className="absolute top-2 left-2">
        <button
          type="button"
          aria-label={`${title} actions`}
          aria-haspopup="menu"
          aria-expanded={menu}
          onClick={() => setMenu((m) => !m)}
          className="flex size-8 items-center justify-center rounded-full text-muted opacity-0 transition-opacity group-hover/tile:opacity-100 hover:bg-surface hover:text-ink focus-visible:opacity-100 aria-expanded:opacity-100 [@media(hover:none)]:opacity-100"
        >
          <Icon name="more" size={18} />
        </button>
        <AnimatePresence>
          {menu && (
            <motion.div
              role="menu"
              initial={{ opacity: 0, y: -4, scale: 0.96 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: -4, scale: 0.96 }}
              transition={{ duration: 0.18 }}
              className="absolute left-0 z-30 mt-1 w-44 origin-top-left rounded-[18px] bg-surface p-1.5 text-left shadow-[var(--shadow-lift)]"
            >
              {port && running && (
                <a role="menuitem" href={appUrl(port, stack.app.scheme, stack.app.path)} target="_blank" rel="noopener" className="menu-item">
                  <Icon name="external" size={16} /> Open
                </a>
              )}
              {isAdmin && !running && (
                <button role="menuitem" type="button" className="menu-item" onClick={() => run(stack.state === "not_deployed" ? "up" : "start")}>
                  <Icon name="play" size={16} /> Start
                </button>
              )}
              {isAdmin && running && (
                <>
                  <button role="menuitem" type="button" className="menu-item" onClick={() => run("restart")}>
                    <Icon name="restart" size={16} /> Restart
                  </button>
                  <button role="menuitem" type="button" className="menu-item" onClick={() => run("stop")}>
                    <Icon name="stop" size={16} /> Stop
                  </button>
                </>
              )}
              <a role="menuitem" href={href("containers", stack.name)} className="menu-item">
                <Icon name="settings" size={16} /> Manage
              </a>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </motion.div>
  );
}

function NativeTile({ app, index }: { app: NativeApp; index: number }) {
  return (
    <motion.a
      layout
      transition={FEATHER_SPRING}
      whileTap={{ scale: 0.97 }}
      href={href(app.id)}
      style={{ animationDelay: `${Math.min(0.42, 0.16 + index * 0.03)}s` }}
      className="tile flex min-h-[164px] animate-enter flex-col items-center justify-center gap-2.5 px-2 pt-[18px] pb-3.5 text-center"
    >
      <span className={`flex size-[58px] items-center justify-center rounded-[18px] ${app.tone}`}>
        <Icon name={app.icon} size={26} />
      </span>
      <span className="mt-1 w-full truncate px-1 text-[14px] font-semibold text-ink">{app.name.replace(/^Feather /, "")}</span>
      <span className="font-mono text-[11.5px] text-muted">{app.category} · built in</span>
    </motion.a>
  );
}

// ---------------------------------------------------------------------------
// Health pill bar (W1 §4.5)
// ---------------------------------------------------------------------------

const TRUST_ICON: Record<string, LineIconName> = {
  backups: "history",
  backup: "history",
  security: "shield",
  tripwires: "flame",
  alerts: "alert",
  health: "alert",
};

function shortDetail(item: TrustItem): string {
  const d = item.detail;
  if (item.id.startsWith("backup")) {
    const m = /Last backup ([^·]+)/.exec(d);
    return m ? m[1]!.trim() : d;
  }
  if (item.id === "security" && /2fa|two-factor|totp/i.test(d) && item.state !== "ok") return "2FA off";
  if (item.id === "tripwires") {
    const m = /(\d+)\s+(?:canar|tripwire|armed)/i.exec(d);
    return m ? `${m[1]} armed` : item.state === "ok" ? "Armed" : "Not armed";
  }
  if (item.state === "ok" && /alert/i.test(item.label)) return "None";
  return d;
}

function HealthRing({ value }: { value: number }) {
  const r = 14;
  const c = 2 * Math.PI * r;
  return (
    <svg width={34} height={34} viewBox="0 0 34 34" aria-hidden="true" className="-rotate-90">
      <circle cx={17} cy={17} r={r} fill="none" stroke="rgba(255,255,255,.18)" strokeWidth={3.2} />
      <circle
        className="ring-draw"
        cx={17}
        cy={17}
        r={r}
        fill="none"
        stroke="#fff"
        strokeWidth={3.2}
        strokeLinecap="round"
        strokeDasharray={`${(value / 100) * c} ${c}`}
      />
    </svg>
  );
}

function HealthBar({ trust, oobe }: { trust: TrustSummary | null; oobe: OobeStatus | null }) {
  if (!trust) return null;
  const items = trust.items;
  const points = items.reduce((sum, i) => sum + (i.state === "ok" ? 1 : i.state === "warn" ? 0.5 : 0), 0);
  const score = items.length ? Math.round((points / items.length) * 100) : 100;
  const security = items.find((i) => i.id === "security");
  const needs2fa = security && security.state !== "ok" && /2fa|two-factor|totp/i.test(security.detail);
  return (
    <section
      aria-label="Server health"
      className="mb-5 flex animate-enter flex-wrap items-center gap-1.5 rounded-[30px] bg-surface p-1.5 shadow-[var(--shadow-card)] [animation-delay:.08s] sm:rounded-full"
    >
      <a
        href={href("monitor")}
        className="flex h-[52px] items-center gap-3 rounded-full bg-ink pr-5 pl-2 text-white transition-transform active:scale-[.98]"
        title={`${items.filter((i) => i.state === "ok").length} of ${items.length} checks passing`}
      >
        <HealthRing value={score} />
        <span className="text-[15px] font-semibold">
          Health <span className="tabular">{score}</span>
        </span>
      </a>
      {items.map((item) => {
        const warn = item.state !== "ok";
        return (
          <a
            key={item.id}
            href={href(item.route)}
            title={item.detail}
            className={`flex h-[44px] items-center gap-2 rounded-full px-3.5 text-[14px] transition-colors ${
              item.state === "critical" ? "bg-bad-soft text-ink" : warn ? "bg-[var(--warn-softer)] text-ink" : "hover:bg-subtle"
            }`}
          >
            <LineIcon
              name={item.state === "ok" && item.id.startsWith("backup") ? "check" : (TRUST_ICON[item.id] ?? "info")}
              size={16}
              className={item.state === "critical" ? "text-rose" : warn ? "text-amber" : "text-green"}
            />
            <span className="font-semibold">{/alert/i.test(item.label) ? "Alerts" : item.label}</span>
            <span className="max-w-[150px] truncate text-muted">{shortDetail(item)}</span>
          </a>
        );
      })}
      {oobe && !oobe.dismissed && oobe.totalCount > 0 && (
        <a href={href("settings")} className="flex h-[44px] items-center gap-2 rounded-full px-3.5 text-[14px] hover:bg-subtle">
          <LineIcon name="check" size={16} className="text-body" />
          <span className="font-semibold">Setup</span>
          <span className="tabular text-muted">
            {oobe.completedCount} of {oobe.totalCount}
          </span>
        </a>
      )}
      {needs2fa && (
        <a href={href("settings")} className="btn btn-warn btn-sm ml-auto h-[44px]! px-4!">
          Turn on 2FA <Icon name="arrowRight" size={15} />
        </a>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------
// Recent activity
// ---------------------------------------------------------------------------

interface ActivityItem {
  key: string;
  ts: number;
  title: string;
  where: string;
  tone: string;
  icon: LineIconName;
}

function ago(ts: number): string {
  const s = Math.max(0, Date.now() / 1000 - ts);
  if (s < 60) return "Just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} hour${s < 7200 ? "" : "s"} ago`;
  const d = Math.floor(s / 86400);
  return d === 1 ? "Yesterday" : `${d} days ago`;
}

function activityFrom(events: SystemEvent[], jobs: JobItem[]): ActivityItem[] {
  const fromEvents: ActivityItem[] = events.map((e) => ({
    key: `e${e.id}`,
    ts: e.ts,
    title: e.title,
    where: e.category.charAt(0).toUpperCase() + e.category.slice(1),
    tone: e.severity === "critical" ? "bg-rosetint text-rosetint-ink" : e.severity === "warning" ? "bg-sand text-sand-ink" : "bg-sky text-sky-ink",
    icon: e.severity === "info" ? "info" : "alert",
  }));
  const fromJobs: ActivityItem[] = jobs.map((j) => ({
    key: `j${j.id}`,
    ts: j.createdAt,
    title: `${j.title}${j.state === "running" ? " (running)" : j.state === "failed" ? " failed" : ""}`,
    where: j.kind.split(".")[0]!.replace(/^\w/, (c) => c.toUpperCase()),
    tone: j.state === "failed" ? "bg-rosetint text-rosetint-ink" : j.state === "running" ? "bg-sky text-sky-ink" : "bg-sage text-sage-ink",
    icon: j.state === "failed" ? "alert" : j.state === "running" ? "refresh" : "check",
  }));
  return [...fromEvents, ...fromJobs].sort((a, b) => b.ts - a.ts).slice(0, 5);
}

function RecentActivity({ items }: { items: ActivityItem[] }) {
  return (
    <section className="card mt-5 animate-enter [animation-delay:.3s]" aria-labelledby="activity-title">
      <div className="mb-3.5 flex items-center justify-between gap-3">
        <h2 id="activity-title" className="text-[17px] font-semibold">
          Recent activity
        </h2>
        <a href={href("monitor")} className="text-[13.5px] font-medium text-ink underline underline-offset-4">
          View log
        </a>
      </div>
      {items.length === 0 ? (
        <p className="text-sm text-muted">Nothing has happened yet. Jobs, alerts and changes will appear here.</p>
      ) : (
        <ul className="grid grid-cols-[repeat(auto-fit,minmax(240px,1fr))] gap-2.5">
          {items.map((item) => (
            <li key={item.key} className="flex min-w-0 items-center gap-3 rounded-[18px] bg-subtle px-3 py-2.5">
              <span className={`flex size-9 flex-none items-center justify-center rounded-[12px] ${item.tone}`}>
                <LineIcon name={item.icon} size={16} />
              </span>
              <span className="min-w-0">
                <span className="block truncate text-[14px] font-medium text-ink">{item.title}</span>
                <span className="block truncate text-[12.5px] text-muted">
                  {ago(item.ts)} · {item.where}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------
// Floating left rail (W1 §2)
// ---------------------------------------------------------------------------

function LeftRail({ unread }: { unread: boolean }) {
  const theme = useTheme();
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const link = "flex size-11 items-center justify-center rounded-full text-white/85 transition-colors hover:bg-white/10 hover:text-white";
  return (
    <nav
      aria-label="Shortcuts"
      className="sticky top-6 hidden w-[60px] flex-none animate-enter flex-col items-center gap-1.5 self-start rounded-full bg-ink py-3 [animation-delay:.1s] min-[900px]:flex"
    >
      {isAdmin && (
        <a href={href("terminal")} className={link} aria-label="Terminal" title="Terminal">
          <Icon name="terminal" size={19} />
        </a>
      )}
      <a href={href("files")} className={link} aria-label="Files" title="Files">
        <LineIcon name="folder" size={19} />
      </a>
      <a href={href("settings")} className={link} aria-label="Settings" title="Settings">
        <Icon name="settings" size={19} />
      </a>
      <span className="my-1 h-px w-7 bg-white/15" />
      <a href={href("monitor")} className={`${link} relative`} aria-label="Alerts" title="Alerts">
        <Icon name="bell" size={19} />
        {unread && <span className="absolute top-2.5 right-2.5 size-2 rounded-full bg-amber" />}
      </a>
      <button type="button" onClick={() => toggleTheme()} className={link} aria-label={theme === "dark" ? "Light mode" : "Dark mode"} title={theme === "dark" ? "Light mode" : "Dark mode"}>
        {theme === "dark" ? <SunIcon size={19} /> : <MoonIcon size={19} />}
      </button>
    </nav>
  );
}

// ---------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------


type View = "overview" | "health" | "activity";

export function Overview() {
  const user = useAuth((s) => s.user);
  const snapshot = useTelemetry((s) => s.snapshot);
  const { stacks, docker, loaded, refresh } = useStacks();
  const { trust, oobe, events, jobs, disks } = useOverviewData();
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("All");
  const [view, setView] = useState<View>("overview");
  const [run, setRun] = useState<RunRequest | null>(null);
  const [now, setNow] = useState(() => new Date());
  const searchRef = useRef<HTMLInputElement>(null);
  const isAdmin = user?.role === "admin";

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => void refresh(), 5000);
    const clock = window.setInterval(() => setNow(new Date()), 30_000);
    return () => {
      window.clearInterval(id);
      window.clearInterval(clock);
    };
  }, [refresh]);

  const categories = useMemo(() => {
    const found = new Set(stacks.map((s) => s.app.category).filter((c): c is string => Boolean(c)));
    found.delete("System");
    return ["All", ...[...found].sort(), ...(stacks.some((s) => s.app.category === "System") ? ["System"] : [])];
  }, [stacks]);

  const q = query.trim().toLowerCase();
  const installed = stacks.filter(
    (s) => (category === "All" || s.app.category === category) && (stackTitle(s).toLowerCase().includes(q) || s.name.includes(q)),
  );
  const builtIn = Object.values<NativeApp>(nativeApps).filter(
    (app) => app.category === "Media" && (category === "All" || category === "Media") && app.name.toLowerCase().includes(q),
  );
  const runningCount = stacks.filter((s) => s.state === "running" || s.state === "partial").length;
  const activity = activityFrom(events, jobs);
  const unread = events.some((e) => e.severity !== "info");

  const lastChecked = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const subtitle = snapshot
    ? `${snapshot.host.os} · up ${formatUptime(snapshot.host.uptimeSecs)} · last checked ${lastChecked}`
    : "Connecting to your server…";

  return (
    <div className="mt-8 flex gap-5">
      <LeftRail unread={unread} />
      <div className="min-w-0 flex-1">
        <section className="animate-enter [animation-delay:.04s]">
          <div className="flex items-center gap-3">
            <h1 className="text-[clamp(34px,4.6vw,48px)] leading-[1.05] font-semibold tracking-[-0.035em] text-ink">
              {greeting()}, {user?.username}
            </h1>
            <HelpButton topic="overview" />
          </div>
          <p className="mt-2 text-[15px] text-muted">{subtitle}</p>
        </section>

        <div className="mt-6 mb-4 flex animate-enter flex-wrap items-center gap-3 [animation-delay:.06s]">
          <div className="seg" role="tablist" aria-label="Overview view">
            {(["overview", "health", "activity"] as const).map((v) => (
              <button key={v} type="button" role="tab" aria-selected={view === v} onClick={() => setView(v)} className="capitalize">
                {v}
              </button>
            ))}
          </div>
          <span className="pill flex h-[46px] items-center gap-2 px-4 text-[14px]">
            <span className={`size-2 rounded-full ${runningCount ? "bg-green" : "bg-amber"}`} />
            <span className="tabular font-semibold">{runningCount}</span>
            <span className="text-muted">app{runningCount === 1 ? "" : "s"} running</span>
          </span>
          <span className="mx-auto hidden items-center gap-2 text-[14px] text-muted lg:flex">
            <Icon name="clock" size={16} />
            {now.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" })} · live
          </span>
          <div className="ml-auto flex items-center gap-2 lg:ml-0">
            <a href={href("files")} className="btn btn-secondary">
              <LineIcon name="folder" size={17} /> Open files
            </a>
            {isAdmin && (
              <a href={href("apps")} className="btn">
                <LineIcon name="download" size={17} /> Install app
              </a>
            )}
          </div>
        </div>

        {view !== "activity" && isAdmin && <RestartNotice />}
        {view !== "activity" && <HealthBar trust={trust} oobe={oobe} />}

        {view === "health" && (
          <div className="animate-enter">
            {isAdmin && <OobeChecklist />}
            <TrustPanel />
            <ProtectionCard />
            <GrabAndGoCard />
            <InternetCard />
            <ReclaimCard />
          </div>
        )}

        {view === "overview" && (
          <>
            <div className="grid grid-cols-[repeat(auto-fit,minmax(240px,1fr))] gap-4 min-[1240px]:grid-cols-4">
              <CpuStat snapshot={snapshot} index={0} />
              <MemoryStat snapshot={snapshot} index={1} />
              <StorageStat snapshot={snapshot} physicalDisks={disks} index={2} />
              <NetworkStat snapshot={snapshot} index={3} />
            </div>

            <section aria-labelledby="apps-title" className="card mt-5 animate-enter p-6! [animation-delay:.2s]">
              <div className="mb-5 flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2.5">
                  <div className="seg seg-ink" role="group" aria-label="Filter apps">
                    {categories.map((c) => (
                      <button key={c} type="button" aria-pressed={c === category} onClick={() => setCategory(c)}>
                        {c}
                      </button>
                    ))}
                  </div>
                  {isAdmin && (
                    <a
                      href={href("apps")}
                      className="flex h-[42px] items-center gap-2 rounded-full border-[1.5px] border-dashed border-line px-4 text-[14px] font-semibold text-ink transition-colors hover:border-[var(--line-strong)] hover:bg-subtle"
                    >
                      <Icon name="plus" size={16} /> Add app
                    </a>
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-4">
                  <div className="flex items-baseline gap-2.5">
                    <h2 id="apps-title" className="text-[22px] font-semibold tracking-[-0.02em]">
                      Apps
                    </h2>
                    <span className="tabular text-[13.5px] text-muted">
                      {stacks.length} installed · {runningCount} running
                    </span>
                  </div>
                  <label className="flex h-[44px] w-full items-center gap-2.5 rounded-full bg-subtle pr-2 pl-4 text-muted sm:w-[300px]">
                    <LineIcon name="search" size={16} />
                    <input
                      ref={searchRef}
                      type="search"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      placeholder="Search apps"
                      aria-label="Search apps"
                      className="min-w-0 flex-1 bg-transparent text-sm text-ink outline-none"
                    />
                    <kbd className="rounded-md bg-surface px-1.5 py-0.5 text-[10.5px] text-muted">Ctrl K</kbd>
                  </label>
                </div>
              </div>

              {docker && !docker.available && (
                <div className="mb-4">
                  <Notice tone="warn">Docker is not running on this server, so apps cannot be started and their status is unknown.</Notice>
                </div>
              )}

              <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-3.5">
                {installed.map((stack, index) => (
                  <AppTile key={stack.name} stack={stack} index={index} onRun={setRun} />
                ))}
                {builtIn.map((app, index) => (
                  <NativeTile key={app.id} app={app} index={installed.length + index} />
                ))}
              </div>

              {loaded && installed.length === 0 && builtIn.length === 0 && (
                <div className="mt-4">
                  {q ? (
                    <EmptyState icon="search" illustration="noResults" title={`No apps match “${query}”`}>
                      Try a different search term or switch back to All.
                    </EmptyState>
                  ) : (
                    <EmptyState icon="apps" illustration="noApps" title="No apps installed yet">
                      Install apps from the App Store; they will show up here.
                    </EmptyState>
                  )}
                </div>
              )}

            </section>
          </>
        )}

        {view !== "health" && <RecentActivity items={view === "activity" ? activityFrom(events, jobs) : activity} />}
      </div>
      <RunDialog request={run} onClose={() => setRun(null)} onFinished={() => void refresh()} />
    </div>
  );
}

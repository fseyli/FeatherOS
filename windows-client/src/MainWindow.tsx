import { ClipboardCard, TogetherLayer } from "./Together";
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import {
  callBackend,
  formatBytes,
  formatRelativeTime,
  formatSpeed,
  formatUptime,
  isTauriRuntime,
  type ClientConfig,
  type ClientStatePayload,
  type DesktopSettings,
  type FolderSyncReport,
  type PeerDevice,
  type PeerRecent,
  type SmbMountResult,
} from "./lib/bridge";
import type { LineIconName } from "./lib/lineIcons";
import { MoviesPage, MusicBar, MusicPage, PhotosPage } from "./Media";
import { SignIn } from "./SignIn";
import { setThemeChoice, themeChoice, type ThemeChoice } from "./lib/theme";
import { AnimatedFigure, greeting, Icon, IconTile, routeLabel, Section, toast, Toasts, useServer, type Tone } from "./ui";

type View = "home" | "storage" | "sync" | "backup" | "peerdrop" | "transfers" | "photos" | "music" | "movies" | "apps" | "settings";

const NAV: { id: View; label: string; icon: LineIconName }[] = [
  { id: "home", label: "Home", icon: "grid" },
  { id: "storage", label: "Main Storage", icon: "disk" },
  { id: "sync", label: "Sync", icon: "refresh" },
  { id: "backup", label: "PC Backup", icon: "history" },
  { id: "peerdrop", label: "PeerDrop", icon: "upload" },
  { id: "transfers", label: "Transfers", icon: "download" },
  { id: "photos", label: "Photos", icon: "app-gallery" },
  { id: "music", label: "Music", icon: "app-music" },
  { id: "movies", label: "Movies", icon: "app-movies" },
  { id: "apps", label: "Apps", icon: "box" },
];

type Server = ReturnType<typeof useServer>;

export function MainWindow() {
  const server = useServer(3000);
  const [view, setView] = useState<View>(() => (new URLSearchParams(location.search).get("view") as View) || "home");
  const mainRef = useRef<HTMLElement>(null);
  useEffect(() => {
    mainRef.current?.scrollTo({ top: 0 });
  }, [view]);
  const [received, setReceived] = useState(0);

  // The tray popup asks this window to show a page.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let un: (() => void) | undefined;
    let un2: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(({ listen }) => {
      void listen<string>("navigate", (e) => setView((e.payload as View) || "home")).then((u) => (un = u));
      void listen<{ fileName: string }[]>("peerdrop-received", (e) => {
        setReceived((n) => n + e.payload.length);
        toast(true, e.payload.length === 1 ? `Received ${e.payload[0]!.fileName}` : `Received ${e.payload.length} files`);
      }).then((u) => (un2 = u));
    });
    return () => {
      un?.();
      un2?.();
    };
  }, []);

  if (!server.state) return <div className="h-screen bg-win" />;
  if (!server.state.paired) {
    return (
      <>
        <SignIn onPaired={() => void server.refreshState()} />
        <Toasts />
      </>
    );
  }

  return (
    <div className="flex h-screen gap-3 bg-win p-3">
      <Sidebar server={server} view={view} setView={setView} badge={received} />
      <main ref={mainRef} className="card min-w-0 flex-1 overflow-y-auto rounded-[16px] px-10 py-9">
        <div key={view} className="page-fade">
        {view === "home" && <Home server={server} setView={setView} />}
        {view === "storage" && <MainStorage server={server} />}
        {view === "sync" && <SyncPage server={server} />}
        {view === "backup" && <BackupPage server={server} />}
        {view === "peerdrop" && <PeerDropPage server={server} />}
        {view === "transfers" && <TransfersPage onSeen={() => setReceived(0)} />}
        {view === "photos" && <PhotosPage deviceId={server.state.config.deviceId} deviceName={server.state.config.deviceName} />}
        {view === "music" && <MusicPage />}
        {view === "movies" && <MoviesPage />}
        {view === "apps" && <AppsPage />}
        {view === "settings" && <SettingsPage server={server} />}
        </div>
      </main>
      <MusicBar />
      <TogetherLayer onSignedOut={server.setState} />
      <Toasts />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

/** The signed-in account (name and picture), shown at the bottom of the sidebar. */
function useAccount(online: boolean) {
  const [account, setAccount] = useState<{ username: string; displayName: string | null; avatar: string | null } | null>(null);
  useEffect(() => {
    if (!online) return;
    const load = () => void callBackend<{ username: string; displayName: string | null; avatar: string | null }>("account_profile").then(setAccount).catch(() => {});
    load();
    // Pick up a new picture set on the web without restarting.
    const id = window.setInterval(load, 5 * 60_000);
    return () => window.clearInterval(id);
  }, [online]);
  return account;
}

function Avatar({ name, src, size = 34 }: { name: string; src: string | null; size?: number }) {
  const letters = name.split(/[._\-\s]+/).filter(Boolean).map((p) => p[0]).join("").slice(0, 2).toUpperCase() || "?";
  return src ? (
    <img src={src} alt="" className="flex-none rounded-full object-cover" style={{ width: size, height: size }} />
  ) : (
    <span className="flex flex-none items-center justify-center rounded-full bg-panel font-semibold text-white" style={{ width: size, height: size, fontSize: size * 0.36 }}>
      {letters}
    </span>
  );
}

function Sidebar({ server, view, setView, badge }: { server: Server; view: View; setView: (v: View) => void; badge: number }) {
  const { state, live, online } = server;
  const t = live?.telemetry;
  const pct = t && t.diskTotal ? Math.round(((t.diskTotal - t.diskFree) / t.diskTotal) * 100) : 0;
  const account = useAccount(online);
  // Collapsed: icons only, remembered between launches.
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem("feather-sidebar") === "collapsed");
  const toggle = () =>
    setCollapsed((c) => {
      localStorage.setItem("feather-sidebar", c ? "open" : "collapsed");
      return !c;
    });
  if (collapsed) {
    return (
      <aside className="flex w-[64px] flex-none flex-col items-center gap-3 transition-[width] duration-300">
        <button type="button" className="card flex size-[64px] items-center justify-center rounded-[16px]" onClick={toggle} aria-label="Expand sidebar" title="Expand sidebar">
          <span className="relative flex size-10 items-center justify-center rounded-[13px] bg-panel text-white">
            <Icon name="feather" size={19} strokeWidth={2} />
            <span className={`absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full ring-2 ring-[var(--surface)] ${online ? "bg-good" : "bg-bad"}`} />
          </span>
        </button>
        <nav className="flex flex-col items-center gap-1">
          {NAV.map((n) => (
            <button key={n.id} type="button" title={n.label} aria-label={n.label} className={`nav-item relative size-11 justify-center px-0! ${view === n.id ? "active" : ""}`} onClick={() => setView(n.id)}>
              <Icon name={n.icon} size={19} />
              {n.id === "transfers" && badge > 0 && <span className="absolute top-1.5 right-1.5 size-2 rounded-full bg-good" />}
            </button>
          ))}
        </nav>
        <div className="mt-auto flex flex-col items-center gap-1">
          <button type="button" title="Open web dashboard" aria-label="Open web dashboard" className="nav-item size-11 justify-center px-0!" onClick={() => void callBackend("open_dashboard", { hashRoute: null })}>
            <Icon name="ext" size={18} />
          </button>
          <button type="button" title="Settings" aria-label="Settings" className={`nav-item size-11 justify-center px-0! ${view === "settings" ? "active" : ""}`} onClick={() => setView("settings")}>
            <Icon name="sliders" size={18} />
          </button>
          <button type="button" title={account?.username ?? "Account"} aria-label="Account" className="mt-1 rounded-full" onClick={() => void callBackend("open_dashboard", { hashRoute: "settings/account" })}>
            <Avatar name={account?.displayName || account?.username || "?"} src={account?.avatar ?? null} size={36} />
          </button>
        </div>
      </aside>
    );
  }
  return (
    <aside className="flex w-[232px] flex-none flex-col gap-3">
      <div className="card flex items-center gap-3 rounded-[16px] p-3">
        <span className="flex size-10 items-center justify-center rounded-[13px] bg-panel text-white">
          <Icon name="feather" size={19} strokeWidth={2} />
        </span>
        <div className="min-w-0 flex-1 leading-tight">
          <div className="truncate text-[14.5px] font-semibold">{state?.config.serverName}</div>
          <div className="flex items-center gap-1.5 font-mono text-[12px] text-muted">
            <span className={`size-1.5 rounded-full ${online ? "bg-good" : "bg-bad"}`} />
            <span className="truncate">{t?.primaryIp ?? live?.endpoint.host ?? "offline"}</span>
          </div>
        </div>
        <button type="button" className="flex size-8 flex-none items-center justify-center rounded-full text-muted hover:bg-soft hover:text-ink" onClick={toggle} aria-label="Collapse sidebar" title="Collapse sidebar">
          <Icon name="chevronLeft" size={17} />
        </button>
      </div>
      <nav className="no-scrollbar flex min-h-0 flex-col gap-1 overflow-y-auto">
        {NAV.map((n) => (
          <button key={n.id} type="button" className={`nav-item ${view === n.id ? "active" : ""}`} onClick={() => setView(n.id)}>
            <Icon name={n.icon} size={18} />
            <span className="flex-1">{n.label}</span>
            {n.id === "transfers" && badge > 0 && <span className="tabular text-[12px] font-semibold">{badge}</span>}
          </button>
        ))}
      </nav>
      <div className="mt-auto flex flex-none flex-col gap-1">
        <div className="rounded-[16px] bg-panel p-4 text-white">
          <div className="text-[12.5px] text-on-panel-muted">Main Storage · {state?.config.smb.driveLetter}:</div>
          <div className="mt-1 text-[24px] font-semibold tracking-[-0.02em] tabular">
            {t ? formatBytes(t.diskFree).replace(/ (\w+)$/, "") : "—"}
            <span className="ml-1 text-[14px] font-normal text-on-panel-muted">{t ? `${formatBytes(t.diskFree).split(" ")[1]} free` : ""}</span>
          </div>
          <div className="mt-3 h-1.5 overflow-hidden rounded-full bg-panel-3">
            <div className="grow h-full rounded-full bg-white" style={{ width: `${pct}%` }} />
          </div>
        </div>
        <button type="button" className="nav-item" onClick={() => void callBackend("open_dashboard", { hashRoute: null })}>
          <Icon name="ext" size={18} /> Open web dashboard
        </button>
        <button type="button" className={`nav-item ${view === "settings" ? "active" : ""}`} onClick={() => setView("settings")}>
          <Icon name="sliders" size={18} /> Settings
        </button>
        {account && (
          <button type="button" className="mt-1 flex items-center gap-2.5 rounded-[14px] px-2 py-1.5 text-left hover:bg-soft" onClick={() => void callBackend("open_dashboard", { hashRoute: "settings/account" })} title="Change your picture and password on the web dashboard">
            <Avatar name={account.displayName || account.username} src={account.avatar} />
            <span className="min-w-0 leading-tight">
              <span className="block truncate text-[13.5px] font-semibold">{account.displayName || account.username}</span>
              <span className="block truncate text-[12px] text-muted">Account</span>
            </span>
          </button>
        )}
      </div>
    </aside>
  );
}

// ---------------------------------------------------------------------------
// Shared bits
// ---------------------------------------------------------------------------

function PageHead({ title, sub, actions }: { title: string; sub?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="rise mb-7 flex flex-wrap items-end justify-between gap-4">
      <div className="min-w-0">
        <h1 className="text-[30px] leading-tight font-semibold tracking-[-0.03em]">{title}</h1>
        {sub && <p className="mt-1.5 text-[14.5px] text-muted">{sub}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2.5">{actions}</div>}
    </div>
  );
}

function BlackCard({ label, value, unit, foot, chip, i = 0, mono }: { label: string; value: string; unit?: string; foot: ReactNode; chip?: ReactNode; i?: number; mono?: boolean }) {
  return (
    <div className="stat rise" style={{ ["--i" as string]: i }}>
      <div className="flex items-center justify-between gap-2">
        <span className="text-[13.5px] text-on-panel-muted">{label}</span>
        {chip}
      </div>
      <div>
        <div className={mono ? "font-mono text-[24px] font-medium" : "stat-num"}>
          {mono ? value : <AnimatedFigure text={value} />}
          {unit && <span className="stat-unit">{unit}</span>}
        </div>
        <div className="mt-2 text-[13px] text-on-panel-muted">{foot}</div>
      </div>
    </div>
  );
}

async function act(fn: () => Promise<unknown>, ok?: string): Promise<boolean> {
  try {
    const res = await fn();
    toast(true, ok ?? (typeof res === "string" ? res : "Done"));
    return true;
  } catch (err) {
    toast(false, String(err).replace(/^Error:\s*/, ""));
    return false;
  }
}

const mount = () => act(async () => (await callBackend<SmbMountResult>("mount_smb", { password: null })).message);
const uploadToServer = () =>
  act(async () => {
    const n = await callBackend<number>("peerdrop_pick_and_send", { to: "server" });
    return n ? `Uploaded ${n} file${n === 1 ? "" : "s"} to /DATA/Inbox` : "Nothing selected";
  });

function folderTone(i: number): Tone {
  return (["sky", "rose", "neutral", "sage", "sand", "lav"] as Tone[])[i % 6]!;
}

// ---------------------------------------------------------------------------
// Home (D4)
// ---------------------------------------------------------------------------

function Home({ server, setView }: { server: Server; setView: (v: View) => void }) {
  const { state, live, online } = server;
  const t = live?.telemetry;
  const cfg = state!.config;
  const [peers, setPeers] = useState<PeerDevice[]>([]);
  useEffect(() => {
    void callBackend<PeerDevice[]>("peerdrop_devices").then(setPeers).catch(() => {});
  }, []);
  const route = routeLabel(live?.endpoint.routeKind);
  const enabled = cfg.watchFolders.filter((f) => f.enabled);
  const paused = cfg.watchFolders.length - enabled.length;

  return (
    <>
      <PageHead
        title={`${greeting()}`}
        sub={
          online
            ? `This PC is connected to ${cfg.serverName} over ${route}${cfg.watchFolders.length ? ` · ${enabled.length} of ${cfg.watchFolders.length} folders syncing` : ""}${paused ? ` · ${paused} paused` : ""}.`
            : `Can't reach ${cfg.serverName} right now. ${live?.error ?? ""}`
        }
        actions={
          <>
            <button type="button" className="btn" disabled={!online} onClick={() => void uploadToServer()}>
              <Icon name="upload" size={17} /> Upload files
            </button>
            <button type="button" className="btn btn-d" disabled={!online} onClick={() => void mount()}>
              <Icon name="disk" size={17} /> Open {cfg.smb.driveLetter}: drive
            </button>
          </>
        }
      />

      <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3.5">
        <BlackCard
          i={0}
          label="Connection"
          mono
          value={t?.primaryIp ?? live?.endpoint.host ?? "—"}
          chip={online ? <span className="chip bg-panel-2 text-white before:mr-0.5 before:size-1.5 before:rounded-full before:bg-good before:content-['']">Online</span> : <span className="chip bg-panel-2 text-[#e3a3ae]">Offline</span>}
          foot={t ? `${route} · up ${formatUptime(t.uptimeSecs)}` : "—"}
        />
        <BlackCard i={1} label="Server CPU" value={t ? `${Math.round(t.cpuUsage)}` : "—"} unit="%" foot={t ? `Load ${t.load1.toFixed(2)}${t.cpuTemp != null ? ` · ${Math.round(t.cpuTemp)}°C` : ""}` : "—"} />
        <BlackCard i={2} label="Server memory" value={t ? formatBytes(t.memUsed, 1).split(" ")[0]! : "—"} unit={t ? formatBytes(t.memUsed, 1).split(" ")[1] : undefined} foot={t ? `of ${formatBytes(t.memTotal)}` : "—"} />
        <BlackCard i={3} label="Network" value={t ? formatSpeed(t.rxBps).split(" ")[0]! : "—"} unit={t ? formatSpeed(t.rxBps).split(" ")[1] : undefined} foot={t ? `↓ down · ↑ ${formatSpeed(t.txBps)}` : "—"} />
      </div>

      <div className="mt-3.5 grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3.5">
        {(
          [
            ["Open Main Storage", `${cfg.smb.driveLetter}: in File Explorer`, "disk", "sky", () => void mount()],
            ["Back up this PC", enabled.length ? `${enabled.length} folder${enabled.length === 1 ? "" : "s"} protected` : "Choose folders", "history", "sage", () => setView("backup")],
            ["PeerDrop", peers.length ? `${peers.filter((p) => p.online).length} device${peers.filter((p) => p.online).length === 1 ? "" : "s"} online` : "Send to your phone", "upload", "sand", () => setView("peerdrop")],
            ["Web dashboard", "Opens in browser", "ext", "neutral", () => void callBackend("open_dashboard", { hashRoute: null })],
          ] as [string, string, LineIconName, Tone, () => void][]
        ).map(([title, sub, icon, tone, fn], i) => (
          <button key={title} type="button" onClick={fn} className="tile rise flex items-center gap-3.5 p-4 text-left" style={{ ["--i" as string]: i + 4 }}>
            <IconTile name={icon} tone={tone} />
            <span className="min-w-0">
              <span className="block text-[15px] font-semibold">{title}</span>
              <span className="block truncate text-[13px] text-muted">{sub}</span>
            </span>
          </button>
        ))}
      </div>

      <div className="mt-6 grid gap-5 xl:grid-cols-[minmax(0,1fr)_420px]">
        <div className="flex min-w-0 flex-col">
          <Section
            title="Synced folders"
            action={
              <button type="button" className="btn btn-s" onClick={() => setView("sync")}>
                <Icon name="plus" size={15} /> Add folder
              </button>
            }
          >
            <FolderList cfg={cfg} compact />
          </Section>
        </div>
        <PeerDropPanel peers={peers} online={online} />
      </div>
      <ClipboardCard />
    </>
  );
}

function FolderList({ cfg, compact, onChange }: { cfg: ClientConfig; compact?: boolean; onChange?: (c: ClientConfig) => void }) {
  const [syncing, setSyncing] = useState<string | null>(null);
  if (!cfg.watchFolders.length) {
    return (
      <div className="rounded-[18px] border-[1.5px] border-dashed border-line px-5 py-8 text-center text-[14px] text-muted">
        No folders yet. Pick folders on this PC to keep a copy of them on your server.
      </div>
    );
  }
  return (
    <ul className="flex flex-col">
      {cfg.watchFolders.map((f, i) => (
        <li key={f.id} className="flex items-center gap-3.5 border-t border-line py-3.5 first:border-t-0">
          <IconTile name="doc" tone={folderTone(i)} size={40} radius={12} icon={18} />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <span className="truncate text-[15px] font-semibold">{f.localPath.split(/[\\/]/).pop()}</span>
              {syncing === f.id ? (
                <span className="chip chip-ink">Syncing…</span>
              ) : f.enabled ? (
                <span className="chip chip-good">{f.lastSyncAt ? "Up to date" : "Waiting"}</span>
              ) : (
                <span className="chip chip-neutral">Paused</span>
              )}
            </div>
            <div className="mt-0.5 truncate font-mono text-[12.5px] text-muted">
              {f.localPath} → /DATA/Backups/{cfg.deviceId}/{f.targetFolder}
            </div>
            {!compact && (
              <div className="mt-0.5 text-[12.5px] text-muted">
                {f.filesSynced} files · last sync {formatRelativeTime(f.lastSyncAt)}
              </div>
            )}
          </div>
          {!compact && onChange && (
            <div className="flex items-center gap-2">
              <button
                type="button"
                className="switch"
                role="switch"
                aria-checked={f.enabled}
                aria-label={f.enabled ? "Pause" : "Resume"}
                onClick={() => void callBackend<ClientConfig>("toggle_watch_folder", { id: f.id, enabled: !f.enabled }).then(onChange)}
              />
              <button
                type="button"
                className="btn btn-s"
                disabled={syncing !== null || !f.enabled}
                onClick={async () => {
                  setSyncing(f.id);
                  await act(async () => {
                    const r = await callBackend<FolderSyncReport>("sync_folder_now", { id: f.id });
                    if (r.error) throw new Error(r.error);
                    return `${r.uploaded} uploaded · ${r.skipped} unchanged`;
                  });
                  setSyncing(null);
                }}
              >
                Sync now
              </button>
              <button
                type="button"
                className="btn btn-s"
                aria-label="Remove"
                onClick={() => void callBackend<ClientConfig>("remove_watch_folder", { id: f.id }).then(onChange)}
              >
                <Icon name="trash" size={15} />
              </button>
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}

// ---------------------------------------------------------------------------
// PeerDrop
// ---------------------------------------------------------------------------

function platformIcon(p: string): LineIconName {
  return p === "android" ? "remote" : p === "windows" || p === "macos" ? "vm" : "server";
}

function useDrop(onPaths: (paths: string[]) => void) {
  const [over, setOver] = useState(false);
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let un: (() => void) | undefined;
    void import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent((e) => {
          if (e.payload.type === "over" || e.payload.type === "enter") setOver(true);
          else if (e.payload.type === "leave") setOver(false);
          else if (e.payload.type === "drop") {
            setOver(false);
            onPaths(e.payload.paths);
          }
        })
        .then((u) => (un = u)),
    );
    return () => un?.();
  }, [onPaths]);
  return over;
}

function PeerDropPanel({
  peers,
  online,
  big,
  queued = [],
  onQueuedDone,
}: {
  peers: PeerDevice[];
  online: boolean;
  big?: boolean;
  queued?: string[];
  onQueuedDone?: () => void;
}) {
  const [target, setTarget] = useState<string>("server");
  const [sending, setSending] = useState(false);
  const targets = useMemo(
    () => [...peers.map((p) => ({ id: String(p.id), name: p.deviceName, kind: p.platform === "android" ? "Phone" : p.platform === "windows" ? "PC" : "Device", icon: platformIcon(p.platform), online: p.online })), { id: "server", name: "Server Inbox", kind: "/DATA/Inbox", icon: "server" as LineIconName, online }],
    [peers, online],
  );
  const send = useCallback(
    async (paths: string[] | null) => {
      if (!online) return;
      setSending(true);
      await act(async () => {
        const n = paths ? await callBackend<number>("peerdrop_send", { paths, to: target }) : await callBackend<number>("peerdrop_pick_and_send", { to: target });
        const name = targets.find((x) => x.id === target)?.name ?? "device";
        return n ? `Sent ${n} file${n === 1 ? "" : "s"} to ${name}` : "Nothing selected";
      });
      setSending(false);
    },
    [online, target, targets],
  );
  const over = useDrop(useCallback((paths: string[]) => void send(paths), [send]));

  return (
    <section className={`rise flex flex-col gap-4 rounded-[24px] bg-panel p-6 text-white ${big ? "" : "self-start"}`} style={{ ["--i" as string]: 8 }}>
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-[19px] font-semibold">PeerDrop</h2>
        <span className="chip bg-panel-2 text-on-panel-muted">Through your server · works away from home</span>
      </div>
      <button
        type="button"
        disabled={!online || sending}
        onClick={() => void send(null)}
        className={`flex flex-col items-center justify-center gap-2 rounded-[20px] border-[1.5px] border-dashed px-4 py-9 text-center transition-colors ${
          over ? "border-white bg-white/10" : "border-white/25 hover:bg-white/5"
        }`}
      >
        <Icon name="peer" size={34} />
        <span className="mt-1 text-[15px] font-semibold">{sending ? "Sending…" : "Drop files to send"}</span>
        <span className="text-[13px] text-on-panel-muted">or click to choose · up to 128 MB each</span>
      </button>
      {queued.length > 0 && (
        <div className="flex flex-wrap items-center gap-3 rounded-[18px] bg-panel-2 px-4 py-3">
          <Icon name="send" size={18} />
          <div className="min-w-0 flex-1">
            <div className="text-[14px] font-semibold">
              {queued.length === 1 ? queued[0]!.split(/[\\/]/).pop() : `${queued.length} files from Explorer`}
            </div>
            <div className="text-[12.5px] text-on-panel-muted">Choose where it goes below, then send.</div>
          </div>
          <button type="button" className="btn btn-s" disabled={!online || sending} onClick={() => void send(queued).then(() => onQueuedDone?.())}>
            Send
          </button>
          <button type="button" className="btn btn-s btn-ghost text-on-panel-muted!" onClick={() => onQueuedDone?.()}>
            Clear
          </button>
        </div>
      )}
      <div className="grid grid-cols-3 gap-2.5">
        {targets.slice(0, big ? 9 : 3).map((d) => (
          <button
            key={d.id}
            type="button"
            onClick={() => setTarget(d.id)}
            aria-pressed={target === d.id}
            className={`flex flex-col items-center gap-1.5 rounded-[18px] px-2 py-3.5 text-center transition-colors ${target === d.id ? "bg-white text-panel" : "bg-panel-2 hover:bg-panel-3"}`}
          >
            <span className={`flex size-9 items-center justify-center rounded-[11px] ${target === d.id ? "bg-soft" : "bg-panel-3"}`}>
              <Icon name={d.icon} size={17} />
            </span>
            <span className="w-full truncate text-[13.5px] font-semibold">{d.name}</span>
            <span className={`flex items-center gap-1 text-[11.5px] ${target === d.id ? "text-muted" : "text-on-panel-muted"}`}>
              <span className={`size-1.5 rounded-full ${d.online ? "bg-good" : "bg-muted/50"}`} />
              {d.kind}
            </span>
          </button>
        ))}
      </div>
      {peers.length === 0 && (
        <p className="text-[12.5px] text-on-panel-muted">Pair your phone with the Feather Android app to send files to it. Files for this PC are saved in Downloads\Feather PeerDrop.</p>
      )}
    </section>
  );
}

function PeerDropPage({ server }: { server: Server }) {
  const [peers, setPeers] = useState<PeerDevice[]>([]);
  const [error, setError] = useState<string | null>(null);
  // Files from Explorer's "Send with Feather", waiting for a device to be chosen.
  const [queued, setQueued] = useState<string[]>([]);
  useEffect(() => {
    const take = () => void callBackend<string[]>("take_pending_send").then((p) => p.length && setQueued((q) => [...q, ...p])).catch(() => {});
    take();
    let un: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) => listen("send-request", take))
      .then((u) => (un = u))
      .catch(() => {});
    return () => un?.();
  }, []);
  useEffect(() => {
    const load = () =>
      void callBackend<PeerDevice[]>("peerdrop_devices")
        .then((p) => {
          setPeers(p);
          setError(null);
        })
        .catch((e) => setError(String(e)));
    load();
    const id = window.setInterval(load, 15_000);
    return () => window.clearInterval(id);
  }, []);
  return (
    <>
      <PageHead
        title="PeerDrop"
        sub="Send files between this PC, your phone and your server. Files travel through your Feather server, so it works at home and away."
        actions={
          <>
            <button type="button" className="btn" onClick={() => void act(() => callBackend("open_peerdrop_folder"), "Opened the PeerDrop folder")}>
              <Icon name="folder" size={17} /> Received files
            </button>
            <button type="button" className="btn btn-d" onClick={() => void act(async () => `${(await callBackend<unknown[]>("peerdrop_receive_now")).length} new file(s)`)}>
              <Icon name="download" size={17} /> Check for files
            </button>
          </>
        }
      />
      {error && <div className="mb-4 rounded-[14px] bg-warn-soft px-4 py-3 text-[13.5px] text-warn-ink">{error}</div>}
      <PeerDropPanel peers={peers} online={server.online} big queued={queued} onQueuedDone={() => setQueued([])} />
      <div className="mt-6">
        <TransfersList />
      </div>
    </>
  );
}

function TransfersList() {
  const [data, setData] = useState<PeerRecent | null>(null);
  useEffect(() => {
    const load = () => void callBackend<PeerRecent>("peerdrop_recent").then(setData).catch(() => {});
    load();
    const id = window.setInterval(load, 15_000);
    return () => window.clearInterval(id);
  }, []);
  const rows = data?.transfers ?? [];
  return (
    <Section title="Recent transfers">
      {rows.length === 0 && !data?.received.length ? (
        <p className="text-[14px] text-muted">Nothing sent or received yet.</p>
      ) : (
        <ul className="flex flex-col">
          {data?.received.map((r, i) => (
            <li key={`r${i}`} className="flex items-center gap-3.5 border-t border-line py-3 first:border-t-0">
              <IconTile name="download" tone="sage" size={36} radius={11} icon={16} />
              <div className="min-w-0 flex-1">
                <div className="truncate text-[14.5px] font-semibold">{r.fileName}</div>
                <div className="truncate font-mono text-[12px] text-muted">from {r.fromName} · {r.savedTo}</div>
              </div>
              <span className="chip chip-good">Saved</span>
            </li>
          ))}
          {rows.map((r) => (
            <li key={r.id} className="flex items-center gap-3.5 border-t border-line py-3 first:border-t-0">
              <IconTile name="upload" tone="sand" size={36} radius={11} icon={16} />
              <div className="min-w-0 flex-1">
                <div className="truncate text-[14.5px] font-semibold">
                  {r.fileName} <span className="font-normal text-muted">→ {r.toName}</span>
                </div>
                <div className="text-[12.5px] text-muted">
                  from {r.fromName} · {formatBytes(r.size, 1)} · {formatRelativeTime(r.createdAt)}
                </div>
              </div>
              {r.deliveredAt ? <span className="chip chip-good">Delivered</span> : <span className="chip chip-warn">Waiting</span>}
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

function TransfersPage({ onSeen }: { onSeen: () => void }) {
  useEffect(onSeen, [onSeen]);
  return (
    <>
      <PageHead title="Transfers" sub="Files sent and received with PeerDrop." />
      <TransfersList />
    </>
  );
}

// ---------------------------------------------------------------------------
// Main Storage, Sync, Backup
// ---------------------------------------------------------------------------

function MainStorage({ server }: { server: Server }) {
  const cfg = server.state!.config;
  const t = server.live?.telemetry;
  const [drive, setDrive] = useState(cfg.smb.driveLetter);
  const [share, setShare] = useState(cfg.smb.shareName);
  const [user, setUser] = useState(cfg.smb.username);
  const [password, setPassword] = useState("");
  const save = async (e: FormEvent) => {
    e.preventDefault();
    await act(async () => {
      const c = await callBackend<ClientConfig>("save_smb_settings", { driveLetter: drive, shareName: share, username: user });
      server.setState((s) => (s ? { ...s, config: c } : s));
      const r = await callBackend<SmbMountResult>("mount_smb", { password: password || null });
      setPassword("");
      return r.message;
    });
  };
  return (
    <>
      <PageHead
        title="Main Storage"
        sub={`Your server's files as drive ${cfg.smb.driveLetter}: in File Explorer.`}
        actions={
          <>
            <button type="button" className="btn" onClick={() => void act(() => callBackend<string>("unmount_smb", { driveLetter: cfg.smb.driveLetter }))}>
              Disconnect drive
            </button>
            <button type="button" className="btn btn-d" disabled={!server.online} onClick={() => void mount()}>
              <Icon name="disk" size={17} /> Open {cfg.smb.driveLetter}:
            </button>
          </>
        }
      />
      <div className="grid gap-3.5 sm:grid-cols-3">
        <BlackCard label="Free space" value={t ? formatBytes(t.diskFree).split(" ")[0]! : "—"} unit={t ? formatBytes(t.diskFree).split(" ")[1] : undefined} foot={t ? `of ${formatBytes(t.diskTotal)} · ${Math.round(t.diskUsedPct)}% used` : "—"} />
        <BlackCard i={1} label="Share" mono value={`\\\\${server.live?.endpoint.host ?? "server"}\\${cfg.smb.shareName}`} foot="SMB on the home network" />
        <BlackCard i={2} label="Drive letter" value={`${cfg.smb.driveLetter}:`} foot={`Signed in as ${cfg.smb.username}`} />
      </div>
      <form onSubmit={save} className="mt-7 grid max-w-[720px] gap-4 sm:grid-cols-2">
        <label className="field">
          Drive letter
          <input className="input font-mono uppercase" maxLength={1} value={drive} onChange={(e) => setDrive(e.target.value.toUpperCase().replace(/[^D-Z]/g, ""))} />
        </label>
        <label className="field">
          Shared folder on the server
          <input className="input" value={share} onChange={(e) => setShare(e.target.value)} />
        </label>
        <label className="field">
          SMB user
          <input className="input" value={user} onChange={(e) => setUser(e.target.value)} />
        </label>
        <label className="field">
          SMB password (only needed once)
          <input className="input" type="password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        <div className="sm:col-span-2">
          <button type="submit" className="btn btn-d">Save and connect</button>
          <p className="mt-2 text-[12.5px] text-muted">Windows remembers the password in Credential Manager. Shares only work on the home network.</p>
        </div>
      </form>
    </>
  );
}

function SyncPage({ server }: { server: Server }) {
  const cfg = server.state!.config;
  const setCfg = (c: ClientConfig) => server.setState((s) => (s ? { ...s, config: c } : s));
  return (
    <>
      <PageHead
        title="Sync"
        sub="Folders on this PC that Feather keeps copied to your server. Changes upload a few seconds after you save; nothing is deleted on the server."
        actions={
          <button
            type="button"
            className="btn btn-d"
            onClick={() =>
              void act(async () => {
                const picked = await callBackend<string | null>("pick_watch_folder");
                if (!picked) return "Nothing selected";
                setCfg(await callBackend<ClientConfig>("add_watch_folder", { localPath: picked, targetFolder: null }));
                return "Folder added";
              })
            }
          >
            <Icon name="plus" size={17} /> Add folder
          </button>
        }
      />
      <FolderList cfg={cfg} onChange={setCfg} />
    </>
  );
}

function BackupPage({ server }: { server: Server }) {
  const cfg = server.state!.config;
  const reports = server.state!.recentReports;
  const [running, setRunning] = useState(false);
  const enabled = cfg.watchFolders.filter((f) => f.enabled);
  const last = cfg.watchFolders.reduce<number | null>((m, f) => (f.lastSyncAt && (!m || f.lastSyncAt > m) ? f.lastSyncAt : m), null);
  const files = cfg.watchFolders.reduce((n, f) => n + f.filesSynced, 0);
  return (
    <>
      <PageHead
        title="PC Backup"
        sub={`Every synced folder is copied to /DATA/Backups/${cfg.deviceId} on your server, where the server's own backups protect it too.`}
        actions={
          <button
            type="button"
            className="btn btn-d"
            disabled={running || !enabled.length || !server.online}
            onClick={async () => {
              setRunning(true);
              await act(async () => {
                const r = await callBackend<FolderSyncReport[]>("sync_all_now");
                const up = r.reduce((n, x) => n + x.uploaded, 0);
                const err = r.find((x) => x.error);
                if (err) throw new Error(err.error!);
                await server.refreshState();
                return `Backed up ${r.length} folder${r.length === 1 ? "" : "s"} · ${up} file${up === 1 ? "" : "s"} changed`;
              });
              setRunning(false);
            }}
          >
            <Icon name="play" size={16} /> {running ? "Backing up…" : "Back up now"}
          </button>
        }
      />
      <div className="grid gap-3.5 sm:grid-cols-3">
        <BlackCard label="Folders protected" value={String(enabled.length)} foot={`${cfg.watchFolders.length - enabled.length} paused`} />
        <BlackCard i={1} label="Files backed up" value={files.toLocaleString()} foot="Unchanged files are skipped (SHA-256)" />
        <BlackCard i={2} label="Last backup" value={last ? formatRelativeTime(last) : "Never"} foot="Runs whenever files change" />
      </div>
      <Section title="Recent runs" className="mt-7">
        {reports.length === 0 ? (
          <p className="text-[14px] text-muted">No runs since Feather started.</p>
        ) : (
          <ul>
            {reports.slice(0, 12).map((r, i) => (
              <li key={i} className="flex items-center gap-3 border-t border-line py-3 first:border-t-0">
                <IconTile name={r.error ? "alert" : "check"} tone={r.error ? "rose" : "sage"} size={34} radius={10} icon={15} />
                <div className="min-w-0 flex-1">
                  <div className="text-[14.5px] font-semibold">/DATA/Backups/{cfg.deviceId}/{r.targetFolder}</div>
                  <div className="text-[12.5px] text-muted">
                    {r.error ?? `${r.checked} checked · ${r.uploaded} uploaded · ${formatBytes(r.bytesUploaded, 1)}`}
                  </div>
                </div>
                <span className="text-[12.5px] text-muted">{formatRelativeTime(r.finishedAt)}</span>
              </li>
            ))}
          </ul>
        )}
      </Section>
    </>
  );
}

// ---------------------------------------------------------------------------
// Apps
// ---------------------------------------------------------------------------

interface ServerApp {
  name: string;
  state: string;
  app: { title?: string; icon?: string; category?: string; port?: number };
}

function AppsPage() {
  const [apps, setApps] = useState<ServerApp[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    void callBackend<ServerApp[]>("list_server_apps")
      .then((a) => setApps(Array.isArray(a) ? a : []))
      .catch((e) => setError(String(e)));
  }, []);
  return (
    <>
      <PageHead title="Apps" sub="Apps installed on your server. Click one to manage it in the web dashboard." />
      {error && <div className="rounded-[14px] bg-warn-soft px-4 py-3 text-[13.5px] text-warn-ink">{error}</div>}
      {apps && apps.length === 0 && <p className="text-[14px] text-muted">No apps installed yet.</p>}
      <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-3.5">
        {apps?.map((a, i) => (
          <button
            key={a.name}
            type="button"
            className="tile rise relative flex min-h-[150px] flex-col items-center justify-center gap-2 p-3 text-center"
            style={{ ["--i" as string]: i }}
            onClick={() => void callBackend("open_dashboard", { hashRoute: `containers/${a.name}` })}
          >
            <span className={`absolute top-3 right-3 size-[7px] rounded-full ${a.state === "running" ? "bg-good" : "bg-muted/40"}`} />
            {a.app.icon ? (
              <img src={a.app.icon} alt="" className="size-[54px] rounded-[17px] object-cover" />
            ) : (
              <span className="flex size-[54px] items-center justify-center rounded-[17px] bg-panel text-[21px] font-semibold text-white">{(a.app.title ?? a.name).charAt(0).toUpperCase()}</span>
            )}
            <span className="w-full truncate text-[14px] font-semibold">{a.app.title ?? a.name}</span>
            <span className="font-mono text-[11.5px] text-muted">
              {a.app.category ?? "App"} · {a.app.port ? `:${a.app.port}` : "no port"}
            </span>
          </button>
        ))}
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

function SettingsPage({ server }: { server: Server }) {
  const cfg = server.state!.config;
  const [remote, setRemote] = useState(cfg.vpnUrl ?? "");
  const [mac, setMac] = useState(cfg.quickAction.wolMac ?? "");
  const setCfg = (c: ClientConfig) => server.setState((s: ClientStatePayload | null) => (s ? { ...s, config: c } : s));
  return (
    <>
      <PageHead title="Settings" sub={`This PC: ${cfg.deviceName} · key ${cfg.tokenPrefix ?? "—"}…`} />
      <div className="grid max-w-[760px] gap-6">
        <Section title="Connection">
          <div className="grid gap-4">
            <div className="rounded-[16px] bg-subtle px-4 py-3 text-[14px]">
              <div className="label">Home network address</div>
              <div className="mt-1 font-mono">{cfg.lanUrl ?? "—"}</div>
            </div>
            <label className="field">
              Remote address (HTTPS, used away from home — no VPN needed)
              <input className="input font-mono" placeholder="https://feather.example.ts.net:8443" value={remote} onChange={(e) => setRemote(e.target.value)} />
            </label>
            <div>
              <button type="button" className="btn btn-d" onClick={() => void act(async () => setCfg(await callBackend<ClientConfig>("save_vpn_fallback", { vpnUrl: remote.trim() || null })), "Remote address saved")}>
                Save
              </button>
            </div>
          </div>
        </Section>
        <Section title="Wake-on-LAN">
          <div className="grid gap-4 sm:grid-cols-[1fr_auto] sm:items-end">
            <label className="field">
              Server network card (MAC address)
              <input className="input font-mono" placeholder="6c:4b:90:2b:68:e2" value={mac} onChange={(e) => setMac(e.target.value)} />
            </label>
            <button
              type="button"
              className="btn"
              onClick={() => void act(async () => setCfg(await callBackend<ClientConfig>("save_quick_action", { action: { ...cfg.quickAction, wolMac: mac.trim() || null } })), "Saved")}
            >
              Save
            </button>
          </div>
        </Section>
        <AppearanceSection />
        <NewPcSection />
        <OnDemandSection />
        <DesktopSection />
        <Section title="This PC">
          <div className="flex flex-wrap gap-2.5">
            <button type="button" className="btn" onClick={() => void callBackend("open_dashboard", { hashRoute: "settings" })}>
              <Icon name="ext" size={16} /> Manage devices in the dashboard
            </button>
            <button
              type="button"
              className="btn text-bad!"
              onClick={() => void act(async () => server.setState(await callBackend<ClientStatePayload>("disconnect_server")), "Signed out of the server")}
            >
              Sign out of {cfg.serverName}
            </button>
            <button type="button" className="btn btn-ghost" onClick={() => void callBackend("quit_app")}>
              Quit Feather
            </button>
          </div>
        </Section>
      </div>
    </>
  );
}

/** Light, dark, or the same as Windows; also applies to the tray popup. */
function AppearanceSection() {
  const [choice, setChoice] = useState<ThemeChoice>(themeChoice);
  return (
    <Section title="Appearance">
      <div className="flex flex-wrap items-center gap-4">
        <div className="min-w-0 flex-1">
          <div className="text-[14.5px] font-semibold">Theme</div>
          <div className="text-[13px] text-muted">Also used by the tray popup.</div>
        </div>
        <div className="seg" role="radiogroup" aria-label="Theme">
          {(
            [
              ["system", "Same as Windows"],
              ["light", "Light"],
              ["dark", "Dark"],
            ] as [ThemeChoice, string][]
          ).map(([v, label]) => (
            <button key={v} type="button" role="radio" aria-checked={choice === v} aria-pressed={choice === v} onClick={() => { setThemeChoice(v); setChoice(v); }}>
              {label}
            </button>
          ))}
        </div>
      </div>
    </Section>
  );
}

/** Start with Windows and the Explorer menu: real registry settings, read back after each change. */
function DesktopSection() {
  const [d, setD] = useState<DesktopSettings | null>(null);
  useEffect(() => {
    void callBackend<DesktopSettings>("desktop_settings").then(setD).catch(() => {});
  }, []);
  const set = (cmd: string, on: boolean, ok: string) => void act(async () => setD(await callBackend<DesktopSettings>(cmd, { on })), ok);
  if (!d) return null;
  const rows: { title: string; sub: string; on: boolean; cmd: string }[] = [
    { title: "Start with Windows", sub: "Feather starts quietly in the tray when you sign in.", on: d.startWithWindows, cmd: "set_start_with_windows" },
    { title: "“Send with Feather” in Explorer", sub: "Right-click any file to send it to your phone or server. On Windows 11 it's under Show more options.", on: d.explorerMenu, cmd: "set_explorer_menu" },
  ];
  return (
    <Section title="Windows">
      <div className="grid gap-1">
        {rows.map((r) => (
          <div key={r.cmd} className="flex items-center gap-4 rounded-[16px] px-1 py-2.5">
            <div className="min-w-0 flex-1">
              <div className="text-[14.5px] font-semibold">{r.title}</div>
              <div className="text-[13px] text-muted">{r.sub}</div>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={r.on}
              aria-label={r.title}
              className="switch"
              onClick={() => set(r.cmd, !r.on, `${r.title}: ${r.on ? "off" : "on"}`)}
            />
          </div>
        ))}
      </div>
    </Section>
  );
}

interface PcProfile {
  savedAt: number;
  computerName: string;
  deviceId: string;
  apps: number;
  drives: { letter: string; remote: string }[];
  printers: string[];
  wifi: string[];
  watchFolders: { localPath: string; targetFolder: string }[];
}

/** "New PC in one click": save this PC's setup; restore it on a new or reset PC. */
function NewPcSection() {
  const [wifi, setWifi] = useState(false);
  const [files, setFiles] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [saved, setSaved] = useState<PcProfile[] | null>(null);
  const [log, setLog] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const load = () => void callBackend<PcProfile[]>("pc_profile_list").then(setSaved).catch(() => setSaved([]));
  useEffect(load, []);
  const save = async () => {
    setBusy("save");
    setError(null);
    try {
      const p = await callBackend<PcProfile>("pc_profile_save", { includeWifi: wifi });
      setLog([`Saved: ${p.apps} apps, ${p.drives.length} mapped drives, ${p.printers.length} printers${p.wifi.length ? `, ${p.wifi.length} Wi-Fi networks` : ""}.`]);
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };
  const restore = async (p: PcProfile) => {
    setBusy(p.deviceId);
    setError(null);
    try {
      setLog(await callBackend<string[]>("pc_profile_restore", { deviceId: p.deviceId, restoreFiles: files }));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <Section title="New PC in one click">
      <p className="text-[13px] text-muted">
        Save this PC's setup to Feather: installed apps, mapped drives, printers, Explorer settings and your synced folders. On a new or reset PC, install Feather, sign in and restore it here. App licences and Windows itself aren't copied.
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-3">
        <button type="button" className="btn btn-sm" disabled={busy !== null} onClick={() => void save()}>
          {busy === "save" ? "Saving…" : "Save this PC's setup"}
        </button>
        <label className="flex items-center gap-2 text-[13px]">
          <input type="checkbox" checked={wifi} onChange={(e) => setWifi(e.target.checked)} />
          Include Wi-Fi networks and their passwords
        </label>
      </div>
      {saved && saved.length > 0 && (
        <div className="mt-4">
          <div className="mb-1 text-[13px] font-semibold">Saved PCs</div>
          <ul className="divide-y divide-line">
            {saved.map((p) => (
              <li key={p.deviceId} className="flex flex-wrap items-center gap-3 py-2 text-[13.5px]">
                <span className="min-w-0 flex-1">
                  <span className="font-semibold">{p.computerName || p.deviceId}</span>
                  <span className="text-muted"> · {new Date(p.savedAt * 1000).toLocaleDateString()} · {p.apps} apps · {p.watchFolders.length} folders</span>
                </span>
                <button type="button" className="btn btn-secondary btn-sm" disabled={busy !== null} onClick={() => void restore(p)}>
                  {busy === p.deviceId ? "Restoring…" : "Restore on this PC"}
                </button>
              </li>
            ))}
          </ul>
          <label className="mt-2 flex items-center gap-2 text-[13px]">
            <input type="checkbox" checked={files} onChange={(e) => setFiles(e.target.checked)} />
            Also copy my synced folders back (only files missing here)
          </label>
        </div>
      )}
      {log.length > 0 && (
        <ul className="mt-3 rounded-xl bg-soft px-3 py-2 text-[13px]">
          {log.map((l, i) => (
            <li key={i}>{l}</li>
          ))}
        </ul>
      )}
      {error && <p className="mt-2 text-[13px] text-bad">{error}</p>}
    </Section>
  );
}

/** Files on demand: the server's files in a "Feather" folder, downloaded only when opened. */
function OnDemandSection() {
  const [st, setSt] = useState<{ enabled: boolean; folder: string; added: number | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => void callBackend<{ enabled: boolean; folder: string; added: number | null }>("ondemand_status").then(setSt).catch(() => {}), []);
  const set = async (on: boolean) => {
    setBusy(true);
    setError(null);
    try {
      setSt(await callBackend("ondemand_set", { on }));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  if (!st) return null;
  return (
    <Section title="Files on demand">
      <div className="flex flex-wrap items-center gap-4">
        <div className="min-w-0 flex-1">
          <div className="text-[14.5px] font-semibold">Show the server's files in Explorer</div>
          <div className="text-[13px] text-muted">
            Everything appears in <span className="font-mono">{st.folder}</span> but uses no space until you open it. Right-click for "Always keep on this device" or "Free up space". Read-only: add or change files on the Feather drive.
          </div>
        </div>
        <button type="button" className={st.enabled ? "btn btn-secondary btn-sm" : "btn btn-sm"} disabled={busy} onClick={() => void set(!st.enabled)}>
          {busy ? "Working…" : st.enabled ? "Turn off" : "Turn on"}
        </button>
      </div>
      {st.enabled && st.added !== null && <p className="mt-2 text-[13px] text-muted">{st.added} files and folders listed. New server files appear within 15 minutes.</p>}
      {st.enabled && (
        <button type="button" className="btn btn-secondary btn-sm mt-2" onClick={() => void callBackend("ondemand_open").catch(() => {})}>
          Open the Feather folder
        </button>
      )}
      {error && <p className="mt-2 text-[13px] text-bad">{error}</p>}
    </Section>
  );
}

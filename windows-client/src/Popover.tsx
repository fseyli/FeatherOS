import { useEffect, useRef, useState } from "react";
import { callBackend, isTauriRuntime, formatBytes, formatUptime, type PeerDevice, type SmbMountResult } from "./lib/bridge";
import { Icon, LogoTile, routeLabel, toast, Toasts, useServer } from "./ui";

/** The server cube in the popup hero (D1/D2). */
function ServerCube({ online }: { online: boolean }) {
  return (
    <div className="relative flex h-[150px] items-center justify-center overflow-hidden">
      <span className="pointer-events-none absolute font-mono text-[64px] font-medium tracking-[0.2em] text-[rgb(23_23_22/0.04)] select-none">FEATHER</span>
      <div className={`relative h-[118px] w-[118px] rounded-[30px] bg-panel shadow-[0_18px_30px_-16px_rgb(23_23_22/0.6)] transition-opacity ${online ? "" : "opacity-45"}`}>
        <div className="absolute top-5 left-5 flex flex-col gap-1.5">
          {[0, 1, 2].map((i) => (
            <span key={i} className="h-[3px] w-9 rounded-full bg-white/15" />
          ))}
        </div>
        <span className="absolute right-4 bottom-4 flex size-9 items-center justify-center rounded-[11px] bg-white text-panel">
          <Icon name="feather" size={18} strokeWidth={2} />
        </span>
        <span className={`absolute top-5 right-5 size-2.5 rounded-full ${online ? "live bg-good" : "bg-muted/50"}`} />
      </div>
    </div>
  );
}

function ConnIcon({ name, label, active }: { name: "globe" | "mesh" | "router" | "power"; label: string; active?: boolean }) {
  return (
    <span
      title={label}
      aria-label={label}
      className={`flex size-9 items-center justify-center rounded-full ${active ? "bg-surface text-ink shadow-[var(--shadow-card)]" : "text-muted"}`}
    >
      <Icon name={name} size={17} />
    </span>
  );
}

export function Popover() {
  const { state, live, online, lastOnline, refreshLive } = useServer(4000);
  const [peers, setPeers] = useState<PeerDevice[]>([]);
  const [busy, setBusy] = useState(false);
  const cfg = state?.config;
  const t = live?.telemetry;
  const route = live?.endpoint.routeKind;

  useEffect(() => {
    if (!state?.paired) return;
    const load = () => void callBackend<PeerDevice[]>("peerdrop_devices").then(setPeers).catch(() => setPeers([]));
    load();
    const id = window.setInterval(load, 30_000);
    return () => window.clearInterval(id);
  }, [state?.paired]);

  useEffect(() => {
    const hide = (e: KeyboardEvent) => e.key === "Escape" && void callBackend("hide_popover");
    window.addEventListener("keydown", hide);
    return () => window.removeEventListener("keydown", hide);
  }, []);

  const run = async (fn: () => Promise<unknown>, done?: string) => {
    setBusy(true);
    try {
      const res = await fn();
      if (done) toast(true, done);
      else if (typeof res === "string") toast(true, res);
    } catch (err) {
      toast(false, String(err));
    } finally {
      setBusy(false);
    }
  };

  const openStorage = () =>
    run(async () => {
      const r = await callBackend<SmbMountResult>("mount_smb", { password: null });
      return r.message;
    });

  if (state && !state.paired) {
    return (
      <Shell>
        <div className="flex flex-col items-center gap-4 px-6 py-10 text-center">
          <LogoTile size={56} radius={18} icon={28} />
          <div>
            <div className="text-[17px] font-semibold">Connect Feather to your server</div>
            <p className="mt-1 text-[13px] text-muted">Sign in once and this PC stays connected.</p>
          </div>
          <button type="button" className="btn btn-d w-full" onClick={() => void callBackend("open_main_window", { view: "home" })}>
            Sign in
          </button>
        </div>
      </Shell>
    );
  }

  const ip = t?.primaryIp ?? live?.endpoint.host ?? "—";
  const nearby = peers.filter((p) => p.online).length;
  const lastSeenMin = lastOnline ? Math.max(1, Math.round((Date.now() - lastOnline) / 60000)) : null;

  return (
    <Shell>
      <header className="flex items-center gap-3 px-1 pb-3">
        <LogoTile size={30} radius={10} icon={16} />
        <div className="min-w-0 flex-1 leading-tight">
          <div className="text-[14px] font-semibold">Feather OS</div>
          <div className="truncate text-[12.5px] text-muted">{cfg?.serverName ?? "feather-server"}</div>
        </div>
        <button type="button" className="flex size-8 items-center justify-center rounded-full text-muted hover:bg-soft" aria-label="Open Feather" title="Open Feather" onClick={() => void callBackend("open_main_window", { view: "settings" })}>
          <Icon name="more" size={18} />
        </button>
      </header>

      <div className="card overflow-hidden p-2">
        <ServerCube online={online} />
        <div className="rounded-[18px] bg-subtle p-3.5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <span className="label">{routeLabel(route)}</span>
              {online ? <span className="chip chip-good">Online</span> : <span className="chip chip-bad">Offline</span>}
            </div>
            <div className="flex items-center gap-0.5">
              <ConnIcon name="globe" label="Internet" />
              <ConnIcon name="mesh" label="Remote address" active={online && route === "vpn"} />
              <ConnIcon name="router" label="Wired / LAN" active={online && route === "lan"} />
              <ConnIcon name="power" label="Wake-on-LAN" />
            </div>
          </div>
          <div className={`mt-2.5 font-mono text-[19px] font-medium ${online ? "text-ink" : "text-muted"}`}>{ip}</div>
          <div className="mt-0.5 text-[12.5px] text-muted">
            {online && t ? `Up ${formatUptime(t.uptimeSecs)} · ${Math.round(t.cpuUsage)}% CPU` : lastSeenMin ? `Last seen ${lastSeenMin} min ago` : (live?.error ?? "Looking for your server…")}
          </div>
          <div className="mt-3.5 grid grid-cols-2 gap-2">
            {online ? (
              <>
                <button type="button" className="btn btn-d h-[42px]!" onClick={() => void run(() => callBackend("open_dashboard", { hashRoute: null }))}>
                  <Icon name="ext" size={16} /> Web dashboard
                </button>
                <button type="button" className="btn h-[42px]!" onClick={() => void callBackend("open_main_window", { view: "home" })}>
                  <Icon name="feather" size={16} /> Feather app
                </button>
              </>
            ) : (
              <>
                <button type="button" className="btn btn-d h-[42px]!" disabled={busy} onClick={() => void run(refreshLive, "Checked the connection")}>
                  <Icon name="refresh" size={16} /> Reconnect
                </button>
                <button type="button" className="btn h-[42px]!" disabled={busy} onClick={() => void run(() => callBackend<string>("wake_server"))}>
                  <Icon name="power" size={16} /> Wake server
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      <button
        type="button"
        disabled={!online || busy}
        onClick={() => void openStorage()}
        className={`card relative mt-2.5 flex w-full items-center gap-3 overflow-hidden px-4 py-3.5 text-left transition-transform active:scale-[.98] ${online ? "" : "opacity-55"}`}
      >
        <Icon name="folder" size={64} strokeWidth={1.2} className="absolute -right-2 -bottom-4 text-[rgb(23_23_22/0.06)]" />
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-[14px] font-semibold">
            Open Main Storage {!online && <span className="chip chip-neutral">Unavailable</span>}
          </div>
          <div className="mt-0.5 font-mono text-[12px] text-muted">
            {cfg?.smb.driveLetter ?? "Z"}:\ · {t ? `${formatBytes(t.diskFree)} free` : "—"}
          </div>
        </div>
      </button>

      <div className={`mt-2.5 grid grid-cols-2 gap-2.5 ${online ? "" : "opacity-55"}`}>
        <button type="button" className="card flex flex-col gap-1 p-3.5 text-left" onClick={() => void callBackend("open_main_window", { view: "backup" })}>
          <Icon name="history" size={18} />
          <span className="mt-1.5 text-[14px] font-semibold">Backup</span>
          <span className="text-[12px] text-muted">
            {cfg?.watchFolders.length ? `${cfg.watchFolders.filter((f) => f.enabled).length} folder${cfg.watchFolders.length === 1 ? "" : "s"} protected` : "Not set up"}
          </span>
        </button>
        <button type="button" className="flex flex-col gap-1 rounded-[24px] bg-panel p-3.5 text-left text-white" onClick={() => void callBackend("open_main_window", { view: "peerdrop" })}>
          <Icon name="peer" size={18} />
          <span className="mt-1.5 text-[14px] font-semibold">PeerDrop</span>
          <span className="text-[12px] text-on-panel-muted">{peers.length ? `${nearby} of ${peers.length} online` : "No other devices"}</span>
        </button>
      </div>
      <Toasts />
    </Shell>
  );
}

function Shell({ children }: { children: React.ReactNode }) {
  // Size the popup window to the card so there is no empty band at the bottom.
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el || !isTauriRuntime()) return;
    const fit = () => void callBackend("fit_popover", { height: Math.ceil(el.getBoundingClientRect().height) }).catch(() => {});
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    fit();
    return () => ro.disconnect();
  }, []);
  return (
    <div ref={ref} className="w-screen p-2.5">
      <div className="flex flex-col overflow-hidden rounded-[20px] border border-[var(--line)] bg-[color-mix(in_srgb,var(--surface-2)_96%,transparent)] p-3.5 shadow-[0_24px_48px_-20px_rgb(23_23_22/0.45)] backdrop-blur-xl">
        {children}
      </div>
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";

export interface WatchFolder {
  id: string;
  localPath: string;
  targetFolder: string;
  enabled: boolean;
  lastSyncAt: number | null;
  filesSynced: number;
}

export interface SmbSettings {
  driveLetter: string;
  shareName: string;
  username: string;
}

export interface QuickActionConfig {
  kind: "terminal" | "files" | "wol" | "secondary_smb";
  label: string;
  wolMac: string | null;
  secondaryShare: string | null;
  secondaryDrive: string | null;
}

export interface ClientConfig {
  serverName: string;
  lanUrl: string | null;
  vpnUrl: string | null;
  deviceId: string;
  deviceName: string;
  tokenPrefix: string | null;
  smb: SmbSettings;
  watchFolders: WatchFolder[];
  quickAction: QuickActionConfig;
  autostart: boolean;
  /** "Remember me": stay signed in and remember the server and username. */
  remember?: boolean;
}

export interface DiscoveredServer {
  name: string;
  host: string;
  ip: string;
  port: number;
  url: string;
  version: string | null;
  smb: boolean;
}

export interface ResolvedEndpoint {
  url: string;
  host: string;
  routeKind: "lan" | "vpn" | "offline";
  version: string | null;
}

export interface TelemetrySummary {
  hostname: string;
  cpuUsage: number;
  cpuTemp: number | null;
  memUsed: number;
  memTotal: number;
  rxBps: number;
  txBps: number;
  primaryNic: string | null;
  linkType: string;
  uptimeSecs: number;
  diskUsedPct: number;
  diskFree: number;
  diskTotal: number;
  load1: number;
  primaryIp: string | null;
  logicalCores: number;
}

export interface PeerDevice {
  id: number;
  deviceName: string;
  platform: string;
  lastSeenAt: number | null;
  online: boolean;
}

export interface PeerTransfer {
  id: number;
  fromName: string;
  toDevice: number;
  toName: string;
  fileName: string;
  size: number;
  createdAt: number;
  deliveredAt: number | null;
}

export interface ReceivedFile {
  fileName: string;
  fromName: string;
  savedTo: string;
  size: number;
}

export interface PeerRecent {
  received: ReceivedFile[];
  transfers: PeerTransfer[];
  folder: string;
}

export interface FolderSyncReport {
  folderId: string;
  targetFolder: string;
  checked: number;
  uploaded: number;
  skipped: number;
  bytesUploaded: number;
  error: string | null;
  finishedAt: number;
}

export interface DesktopSettings {
  startWithWindows: boolean;
  explorerMenu: boolean;
  mica: boolean;
}

export interface ClientStatePayload {
  paired: boolean;
  config: ClientConfig;
  endpoint: ResolvedEndpoint | null;
  recentReports: FolderSyncReport[];
}

export interface LiveStatusPayload {
  endpoint: ResolvedEndpoint;
  telemetry: TelemetrySummary | null;
  trustOverall: string | null;
  error: string | null;
}

export interface SmbMountResult {
  mounted: boolean;
  driveLetter: string;
  uncPath: string;
  message: string;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function callBackend<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauriRuntime()) {
    return invoke<T>(cmd, args);
  }
  return previewShim<T>(cmd, args);
}

// Browser-only visual QA shim (never used inside the compiled Tauri desktop app)
const previewState: ClientStatePayload = {
  paired: !new URLSearchParams(window.location.search).has("unpaired"),
  config: {
    serverName: "Feather-Home",
    lanUrl: "http://192.168.1.42:8080",
    vpnUrl: "http://100.88.14.2:8080",
    deviceId: "alex-pc",
    deviceName: "Alex-PC",
    tokenPrefix: "fth_8a4c21e0",
    smb: { driveLetter: "Z", shareName: "Media", username: "admin" },
    watchFolders: [
      {
        id: "wf-1",
        localPath: "C:\\Users\\Alex\\Documents",
        targetFolder: "Documents",
        enabled: true,
        lastSyncAt: Math.floor(Date.now() / 1000) - 420,
        filesSynced: 148,
      },
      {
        id: "wf-2",
        localPath: "D:\\Photos\\RAW",
        targetFolder: "RAW-Photos",
        enabled: true,
        lastSyncAt: Math.floor(Date.now() / 1000) - 1800,
        filesSynced: 612,
      },
    ],
    quickAction: {
      kind: "terminal",
      label: "Web Terminal",
      wolMac: "AA:BB:CC:DD:EE:FF",
      secondaryShare: "AppData",
      secondaryDrive: "Y",
    },
    autostart: true,
  },
  endpoint: {
    url: "http://192.168.1.42:8080",
    host: "192.168.1.42",
    routeKind: "lan",
    version: "0.1.0",
  },
  recentReports: [],
};

async function previewShim<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  switch (cmd) {
    // Screenshot reviews only: ?server=<url>&mt=<media link token> points the
    // media pages at a real local server (read-only GETs).
    case "media_session": {
      const q = new URLSearchParams(window.location.search);
      const base = q.get("server");
      const token = q.get("mt");
      if (!base || !token) throw new Error("No server in this preview");
      return { baseUrl: base, token, expiresAt: Math.floor(Date.now() / 1000) + 43200 } as T;
    }
    case "media_request": {
      const q = new URLSearchParams(window.location.search);
      const path = String(args?.path ?? "");
      if (args?.method !== "GET") throw new Error("The preview is read-only");
      const r = await fetch(`${q.get("server")}${path}${path.includes("?") ? "&" : "?"}mt=${encodeURIComponent(q.get("mt") ?? "")}`);
      const body = (await r.json().catch(() => null)) as { error?: string } | null;
      if (!r.ok) throw new Error(body?.error ?? `HTTP ${r.status}`);
      return body as T;
    }
    case "get_state":
      return structuredClone(previewState) as T;
    case "account_profile":
      return { username: "admin", displayName: "Admin", avatar: null } as T;
    case "discover_servers":
      return [
        {
          name: "Feather OS on feather-home",
          host: "feather-home.local",
          ip: "192.168.1.42",
          port: 8080,
          url: "http://192.168.1.42:8080",
          version: "0.1.0",
          smb: true,
        },
      ] as T;
    case "fetch_live_status":
      return {
        endpoint: previewState.endpoint!,
        telemetry: {
          hostname: "Feather-Home",
          cpuUsage: 14.2,
          cpuTemp: 44.0,
          memUsed: 11.4 * 1024 ** 3,
          memTotal: 32 * 1024 ** 3,
          rxBps: 428_400,
          txBps: 1_240_800,
          primaryNic: "enp4s0",
          linkType: "Ethernet",
          uptimeSecs: 764_200,
          diskUsedPct: 38.5,
          diskFree: 828 * 1024 ** 3,
          diskTotal: 937 * 1024 ** 3,
          load1: 0.2,
          primaryIp: "192.168.1.42",
          logicalCores: 4,
        },
        trustOverall: "ok",
        error: null,
      } as T;
    case "mount_smb":
      return {
        mounted: true,
        driveLetter: `${previewState.config.smb.driveLetter}:`,
        uncPath: `\\\\192.168.1.42\\${previewState.config.smb.shareName}`,
        message: `Opened ${previewState.config.smb.driveLetter}:\\ in File Explorer`,
      } as T;
    case "save_smb_settings":
      previewState.config.smb = {
        driveLetter: String(args?.driveLetter ?? "Z").toUpperCase(),
        shareName: String(args?.shareName ?? "Media"),
        username: String(args?.username ?? "admin"),
      };
      return structuredClone(previewState.config) as T;
    case "run_quick_action":
      return `Executed ${previewState.config.quickAction.label}` as T;
    case "sync_folder_now":
      return {
        folderId: String(args?.id ?? "wf-1"),
        targetFolder: "Documents",
        checked: 148,
        uploaded: 2,
        skipped: 146,
        bytesUploaded: 184_320,
        error: null,
        finishedAt: Math.floor(Date.now() / 1000),
      } as T;
    case "peerdrop_devices":
      return [
        { id: 2, deviceName: "Preview phone", platform: "android", lastSeenAt: Math.floor(Date.now() / 1000) - 30, online: true },
      ] as T;
    case "peerdrop_recent":
      return { received: [], transfers: [], folder: "C:\Users\Preview\Downloads\Feather PeerDrop" } as T;
    case "list_server_apps":
      return [] as T;
    case "desktop_settings":
    case "set_start_with_windows":
    case "set_explorer_menu":
      return { startWithWindows: cmd === "set_start_with_windows" ? Boolean(args?.on) : false, explorerMenu: cmd === "set_explorer_menu" ? Boolean(args?.on) : true, mica: false } as T;
    case "take_pending_send":
      return [] as T;
    case "apply_window_material":
      return false as T;
    case "disconnect_server":
      previewState.paired = false;
      return structuredClone(previewState) as T;
    default:
      return null as T;
  }
}

export function formatBytes(bytes: number, digits = 0): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i >= 3 ? digits : 0)} ${units[i]}`;
}

export function formatUptime(secs: number): string {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (d > 0) return `${d}d ${h}h`;
  if (h > 0) return `${h}h ${m}m`;
  return `${m}m`;
}

export function formatSpeed(bps: number): string {
  if (bps < 1024) return `${bps} B/s`;
  if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(1)} KB/s`;
  return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
}

export function formatRelativeTime(unixSec: number | null): string {
  if (!unixSec) return "Never";
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - unixSec);
  if (diff < 60) return "Just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  return `${Math.floor(diff / 86400)}d ago`;
}

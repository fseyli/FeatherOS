// Mirrors the JSON produced by backend/src/api/telemetry.rs and auth.rs.

export interface User {
  id: number;
  username: string;
  role: "admin" | "member" | "viewer";
  totpEnabled?: boolean;
  sessionId?: string;
}

export interface AuthStatus {
  setupRequired: boolean;
  user: User | null;
  passkeysAvailable?: boolean;
}

export interface HostInfo {
  hostname: string;
  os: string;
  kernel: string;
  arch: string;
  cpuModel: string;
  logicalCores: number;
  uptimeSecs: number;
  bootTime: number;
}

export interface CpuStats {
  usage: number;
  perCore: number[];
  frequencyMhz: number;
  temperature: number | null;
}

export interface MemoryStats {
  total: number;
  used: number;
  available: number;
  swapTotal: number;
  swapUsed: number;
}

export interface DiskStats {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: "hdd" | "ssd" | "unknown";
  removable: boolean;
  total: number;
  available: number;
}

export interface InterfaceStats {
  name: string;
  mac: string;
  addresses: string[];
  rxBps: number;
  txBps: number;
  rxTotal: number;
  txTotal: number;
  virtual: boolean;
}

export interface NetworkStats {
  rxBps: number;
  txBps: number;
  primary: string | null;
  interfaces: InterfaceStats[];
}

export interface TemperatureReading {
  label: string;
  celsius: number;
}

// ---- Docker, stacks and App Store (backend/src/api/{docker,stacks,store}.rs)

export interface DockerInfo {
  available: boolean;
  version?: string;
  apiVersion?: string;
  error?: string;
}

export interface PortInfo {
  ip: string | null;
  private: number;
  public: number | null;
  protocol: string;
}

export interface ContainerInfo {
  id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  created: number;
  ports: PortInfo[];
  project: string | null;
  service: string | null;
}

export interface ImageInfo {
  id: string;
  tags: string[];
  size: number;
  created: number;
  containers: number;
}

export interface AppMeta {
  title?: string;
  icon?: string;
  tagline?: string;
  category?: string;
  port?: number;
  scheme?: string;
  path?: string;
  mainService?: string;
  source?: string;
  appId?: string;
}

export type StackState = "running" | "partial" | "stopped" | "not_deployed";

export interface Stack {
  name: string;
  managed: boolean;
  composePath: string | null;
  state: StackState;
  app: AppMeta;
  containers: ContainerInfo[];
}

export interface StackDetail extends Stack {
  compose: string;
  writable: boolean;
}

export interface Validation {
  valid: boolean;
  errors: string[];
  warnings: string[];
  services: string[];
}

export type StackAction = "up" | "start" | "stop" | "restart" | "pull" | "update" | "down";

export type RunEvent =
  | { type: "line"; stream: "stdout" | "stderr" | "info"; text: string }
  | { type: "done"; code: number }
  | { type: "error"; message: string }
  | { type: "closed" };

export interface StoreSource {
  id: number;
  name: string;
  url: string;
  format: string | null;
  appCount: number;
  lastSyncedAt: number | null;
  lastError: string | null;
}

export interface StoreApp {
  source: number;
  sourceName: string;
  appId: string;
  format: "casaos" | "runtipi" | "compose";
  title: string;
  tagline: string;
  category: string;
  icon: string | null;
  port: number | null;
  architectures: string[];
}

export interface FormField {
  label: string;
  env: string;
  kind: string;
  required: boolean;
  default?: string;
  hint?: string;
  min?: number;
  max?: number;
}

export interface StoreAppDetail extends StoreApp {
  description: string;
  author: string | null;
  version: string | null;
  scheme: string | null;
  path: string | null;
  formFields: FormField[];
  compose: string;
  suggestedName: string;
  screenshots?: string[];
}

// ---- Storage, shares and files (backend/src/api/{storage,shares,files}.rs)

export interface SmartSummary {
  health: "good" | "warning" | "failing" | "standby" | "unknown";
  passed: boolean | null;
  temperature: number | null;
  powerOnHours: number | null;
  wearPercent: number | null;
  reallocatedSectors: number | null;
  pendingSectors: number | null;
  firmware: string | null;
  rotationRpm: number | null;
  messages: string[];
}

export interface Partition {
  name: string;
  path: string;
  size: number;
  fstype: string | null;
  label: string | null;
  uuid: string | null;
  mountpoint: string | null;
}

export interface Disk {
  name: string;
  path: string;
  byId: string | null;
  size: number;
  model: string | null;
  serial: string | null;
  transport: string | null;
  kind: "hdd" | "ssd" | "nvme" | "usb";
  removable: boolean;
  usage: "system" | "zfs" | "mounted" | "formatted" | "free";
  pool: string | null;
  partitions: Partition[];
  smart: SmartSummary | null;
}

export interface Vdev {
  name: string;
  state: string;
  readErrors: number;
  writeErrors: number;
  checksumErrors: number;
  note: string | null;
  children: Vdev[];
}

export interface PoolStatus {
  name: string;
  state: string;
  status: string | null;
  action: string | null;
  scan: string | null;
  errors: string | null;
  vdevs: Vdev[];
}

export interface Pool {
  name: string;
  size: number;
  allocated: number;
  free: number;
  fragmentation: number | null;
  capacity: number;
  health: string;
  status: PoolStatus | null;
  scrubbing: boolean;
  mountpoint: string | null;
}

export interface Dataset {
  name: string;
  used: number;
  available: number;
  referenced: number;
  mountpoint: string | null;
  compression: string;
  compressRatio: string;
  quota: number | null;
  kind: string;
}

export interface ZfsSnapshot {
  name: string;
  dataset: string;
  snapshot: string;
  used: number;
  referenced: number;
  created: number;
}

export interface StorageOverview {
  zfsAvailable: boolean;
  pools: Pool[];
  datasets: Dataset[];
  snapshots: ZfsSnapshot[];
}

export interface SnapshotSchedule {
  id: number;
  dataset: string;
  frequency: "hourly" | "daily" | "weekly";
  keep: number;
  enabled: boolean;
  lastRun: number | null;
  lastError: string | null;
}

export interface ShareUser {
  user: string;
  write: boolean;
}

export interface Share {
  id: number;
  name: string;
  path: string;
  comment: string;
  smb: boolean;
  nfs: boolean;
  readOnly: boolean;
  guest: boolean;
  smbUsers: ShareUser[];
  nfsClients: string;
}

export interface SharesOverview {
  shares: Share[];
  sambaInstalled: boolean;
  nfsInstalled: boolean;
}

export interface FileEntry {
  name: string;
  path: string;
  kind: "dir" | "file" | "link";
  size: number;
  modified: number;
  mode: string | null;
  mime: string | null;
}

export interface Listing {
  path: string;
  parent: string | null;
  entries: FileEntry[];
  total: number;
  available: number;
}

export interface MediaProbe {
  duration: number | null;
  container: string | null;
  videoCodec: string | null;
  audioCodec: string | null;
  width: number | null;
  height: number | null;
  directPlay: boolean;
}

export interface Snapshot {
  ts: number;
  host: HostInfo;
  cpu: CpuStats;
  memory: MemoryStats;
  load: [number, number, number];
  disks: DiskStats[];
  network: NetworkStats;
  temperatures: TemperatureReading[];
}

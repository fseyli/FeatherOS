export interface PairingInfo {
  code: string;
  codeFormatted: string;
  phrase: string;
  rotatesInSecs: number;
  pairedDevices: number;
}

export interface InstallerStatus {
  version: string;
  local: boolean;
  paired: boolean;
  pairingRequired: boolean;
  lanUrl: string;
  imageVerified: boolean;
  unattendedFound: string | null;
  installStatus: "idle" | "running" | "succeeded" | "failed" | "cancelled";
  pairing: PairingInfo | null;
}

export type AutoPowerOnCapability =
  | {
      status: "supported";
      enabled: boolean;
      backend: string;
      attribute_path: string;
      current_value: string;
      enable_value: string;
    }
  | {
      status: "manual_bios";
      vendor_hint: string | null;
      steps: string[];
    };

export interface WolInterface {
  name: string;
  supported: boolean;
  enabled: boolean;
}

export interface PowerCapabilities {
  platform: string;
  deviceKind: "laptop" | "mini_pc" | "desktop" | "server" | "vm" | "unknown";
  deviceLabel: string;
  vendor: string | null;
  productName: string | null;
  hasLidSwitch: boolean;
  lidState: string | null;
  hasBattery: boolean;
  batteryName: string | null;
  batteryPercent: number | null;
  batteryStatus: string | null;
  acOnline: boolean | null;
  chargeLimitSupported: boolean;
  chargeLimitCurrent: number | null;
  chargeLimitPath: string | null;
  autoPowerOn: AutoPowerOnCapability;
  hasWatchdog: boolean;
  watchdogDevice: string | null;
  wolInterfaces: WolInterface[];
  externalUps: string | null;
  performanceProfiles: ("quiet" | "balanced" | "fast")[];
}

export interface PowerProfileConfig {
  lidClosedKeepRunning: boolean;
  neverSleep: boolean;
  screenBlankSecs: number;
  performanceProfile: "quiet" | "balanced" | "fast";
  autoPowerOn: boolean;
  batteryAsUps: boolean;
  batteryShutdownPercent: number;
  batteryChargeLimit: number | null;
  watchdogEnabled: boolean;
  wolInterfaces: string[];
  diskSpindownMinutes: number | null;
  schedule: { enabled: boolean; shutdownTime: string; wakeTime: string } | null;
}

export interface CompatNote {
  severity: "blocking" | "warning" | "optional";
  title: string;
  detail: string;
}

export interface HardwareReport {
  osPlatform: string;
  cpu: {
    model: string;
    architecture: string;
    physicalCores: number;
    logicalThreads: number;
    virtualization: string | null;
    iommu: boolean;
  };
  memory: {
    totalBytes: number;
    ecc: boolean | null;
    recommendation: string;
  };
  gpus: { name: string; driver: string | null; hwTranscode: string | null }[];
  network: {
    name: string;
    kind: "ethernet" | "wifi";
    driver: string | null;
    linkUp: boolean;
    speedMbps: number | null;
    mac: string | null;
    ipv4: string | null;
    ipv6: string | null;
  }[];
  firmware: {
    bootMode: string;
    vendor: string | null;
    version: string | null;
    secureBoot: boolean | null;
    tpmVersion: string | null;
  };
  sensors: {
    temperatureSensors: number;
    raplPowerAvailable: boolean;
    upsDetected: string | null;
  };
  power: PowerCapabilities;
  notes: CompatNote[];
  blockingCount: number;
  warningCount: number;
  optionalCount: number;
}

export interface DiskCandidate {
  disk: {
    name: string;
    path: string;
    byId: string | null;
    size: number;
    model: string | null;
    serial: string | null;
    transport: string | null;
    kind: string;
    removable: boolean;
    usage: string;
    pool: string | null;
    partitions: {
      name: string;
      path: string;
      size: number;
      fstype: string | null;
      label: string | null;
      mountpoint: string | null;
    }[];
    smart: {
      health: string;
      temperature: number | null;
      wearPercent: number | null;
      messages: string[];
    } | null;
  };
  role: "candidate" | "protected_data" | "installer_media" | "too_small";
  recommended: boolean;
  existingOs: string | null;
  existingFeather: boolean;
  reason: string;
}

export interface ImportablePool {
  name: string;
  state: string;
  disks: string[];
  totalBytes: number | null;
  action: string | null;
}

export interface ExistingFeatherInstall {
  diskName: string;
  diskModel: string | null;
  diskSerial: string | null;
  diskById: string | null;
  statePartition: string | null;
  versionHint: string | null;
}

export interface DiskInventory {
  available: boolean;
  note: string | null;
  disks: DiskCandidate[];
  importablePools: ImportablePool[];
  existingFeather: ExistingFeatherInstall | null;
}

export type InstallType =
  | "recommended"
  | "custom"
  | "minimal"
  | "unattended"
  | "repair"
  | "reinstall_keep_data"
  | "factory_reset";

export type DataStoragePlan =
  | { mode: "import_pool"; name: string; read_only_initial: boolean }
  | { mode: "create_pool"; name: string; goal: "most_space" | "balanced" | "safest"; disk_by_ids: string[] }
  | { mode: "defer" };

export interface InstallPlan {
  schemaVersion: number;
  installType: InstallType;
  locale: {
    language: string;
    keyboard: string;
    region: string;
    timezone: string;
  };
  power: PowerProfileConfig;
  systemDisk: {
    byId: string;
    serial: string;
    expectedSizeBytes: number;
    model: string | null;
    encryptLuks2: boolean;
    enrollTpm2: boolean;
  };
  profiles: string[];
  modules: string[];
  dataStorage: DataStoragePlan;
  network: {
    hostname: string;
    interface: string | null;
    mode: "dhcp" | "static";
    addressCidr: string | null;
    gateway: string | null;
    dns: string[];
  };
  account: {
    displayName: string;
    username: string;
    password?: string;
    enablePasskeyOobe: boolean;
    enableTotpOobe: boolean;
    enableSsh: boolean;
    sshAuthorizedKeys: string[];
    telemetryOptIn: boolean;
    autoSecurityUpdates: boolean;
  };
}

export interface PlanValidation {
  valid: boolean;
  errors: string[];
  warnings: string[];
  partitions: {
    number: number;
    label: string;
    fstype: string;
    mountpoint: string;
    sizeBytes: number;
    encrypted: boolean;
  }[];
  footprint: {
    idleRamMb: number;
    diskUsageMb: number;
    suggestedApps: string[];
    isEstimate: boolean;
  };
  serialLast4: string;
}

export interface NetworkCheckReport {
  online: boolean;
  items: {
    id: string;
    label: string;
    ok: boolean;
    detail: string;
    latencyMs: number | null;
  }[];
}

export interface InstallSnapshot {
  status: "idle" | "running" | "succeeded" | "failed" | "cancelled";
  currentStage: number;
  overallPercent: number;
  stages: {
    index: number;
    id: string;
    label: string;
    state: "pending" | "running" | "done" | "skipped" | "failed";
    elapsedSecs: number | null;
    detail: string | null;
  }[];
  bytes: {
    bytesWritten: number;
    bytesTotal: number;
    bytesPerSec: number;
  } | null;
  logs: { ts: string; level: string; text: string }[];
  error: string | null;
  result: {
    hostname: string;
    localUrl: string;
    ipUrl: string | null;
    certFingerprintSha256: string;
    hasRecoveryKey: boolean;
    recoveryKeyConfirmed: boolean;
    mokPassword: string | null;
    reportPath: string;
  } | null;
}

export type InstallEvent =
  | { type: "snapshot"; snapshot: InstallSnapshot }
  | { type: "log"; entry: { ts: string; level: string; text: string } }
  | { type: "done"; status: string; error: string | null };

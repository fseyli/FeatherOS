import type {
  DiskInventory,
  HardwareReport,
  InstallPlan,
  InstallSnapshot,
  InstallerStatus,
  NetworkCheckReport,
  PlanValidation,
} from "./types";

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`/api/installer${path}`, {
    credentials: "same-origin",
    headers: { "Content-Type": "application/json", ...(init?.headers ?? {}) },
    ...init,
  });
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try {
      const body = (await res.json()) as { error?: string };
      if (body.error) msg = body.error;
    } catch {
      /* keep status text */
    }
    throw new Error(msg);
  }
  return (await res.json()) as T;
}

export const installerApi = {
  status: () => req<InstallerStatus>("/status"),
  pair: (code: string) =>
    req<{ paired: boolean }>("/pair", { method: "POST", body: JSON.stringify({ code }) }),
  hardware: () => req<HardwareReport>("/hardware"),
  disks: () => req<DiskInventory>("/disks"),
  blinkDisk: (name: string) =>
    req<{ ok: boolean; message: string }>(`/disks/${encodeURIComponent(name)}/blink`, { method: "POST" }),
  networkCheck: () => req<NetworkCheckReport>("/network/check"),
  enableAutoPowerOn: (enable: boolean) =>
    req<{ verified: boolean }>("/power/auto-on", { method: "POST", body: JSON.stringify({ enable }) }),
  getPlan: () => req<InstallPlan>("/plan"),
  savePlan: (plan: InstallPlan) =>
    req<PlanValidation>("/plan", { method: "PUT", body: JSON.stringify(plan) }),
  validatePlan: (plan: InstallPlan) =>
    req<PlanValidation>("/plan/validate", { method: "POST", body: JSON.stringify(plan) }),
  exportSetupToml: async (plan: InstallPlan): Promise<string> => {
    const res = await fetch("/api/installer/plan/export", {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(plan),
    });
    if (!res.ok) throw new Error("Failed to export setup file");
    return res.text();
  },
  importSetupToml: (toml: string) =>
    req<{ plan: InstallPlan; validation: PlanValidation }>("/plan/import", {
      method: "POST",
      body: JSON.stringify({ toml }),
    }),
  execute: (plan: InstallPlan, confirmSerialLast4: string) =>
    req<{ started: boolean }>("/execute", {
      method: "POST",
      body: JSON.stringify({ plan, confirmSerialLast4 }),
    }),
  cancel: () => req<{ cancelling: boolean }>("/cancel", { method: "POST" }),
  progress: () => req<InstallSnapshot>("/progress"),
  recoveryKey: () => req<{ recoveryKey: string }>("/recovery-key"),
  confirmRecoveryKey: () => req<{ confirmed: boolean }>("/recovery-key/confirm", { method: "POST" }),
  reboot: (action: "reboot" | "poweroff") =>
    req<{ ok: boolean }>("/reboot", { method: "POST", body: JSON.stringify({ action }) }),
};

export function openProgressSocket(): WebSocket {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return new WebSocket(`${proto}//${location.host}/api/installer/progress/ws`);
}

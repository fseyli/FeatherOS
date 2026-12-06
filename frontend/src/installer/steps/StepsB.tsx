import { useState } from "react";
import { FeatherMark } from "../../components/icons";
import { installerApi } from "../api";
import { fmtGiB, Switch } from "../InstallerShell";
import type {
  DiskInventory,
  HardwareReport,
  InstallPlan,
  InstallSnapshot,
  NetworkCheckReport,
  PlanValidation,
} from "../types";

// ---------------------------------------------------------------------------
// Step 6: Profiles & Features (Install05Features)
// ---------------------------------------------------------------------------

const PROFILES = [
  { id: "file_server", title: "File server", desc: "Shares for Windows, Mac and Linux", modules: ["shares", "zfs"] },
  { id: "media_server", title: "Media server", desc: "Movies, music and photos at home", modules: ["docker", "gpu", "shares"] },
  { id: "backup_target", title: "Backup target", desc: "Time Machine, PCs, other servers", modules: ["shares", "zfs"] },
  { id: "home_lab", title: "Home lab", desc: "Virtual machines and dev tools", modules: ["docker", "kvm", "zfs"] },
  { id: "smart_home", title: "Smart home", desc: "Home automation hub", modules: ["docker"] },
  { id: "self_hosted", title: "Self-hosted apps", desc: "Cloud, passwords, notes", modules: ["docker", "tailscale"] },
  { id: "developer", title: "Developer", desc: "Git, CI runners, databases", modules: ["docker"] },
  { id: "minimal", title: "Just the basics", desc: "Decide everything later", modules: [] },
];

const MODULES = [
  { id: "shares", title: "Network shares", desc: "SMB and NFS · ~40 MB RAM" },
  { id: "docker", title: "App runtime (Docker)", desc: "Needed for the App Store · ~150 MB RAM" },
  { id: "zfs", title: "ZFS storage", desc: "Pools, snapshots, scrubs · ~1 GB cache RAM" },
  { id: "tailscale", title: "Remote access (Tailscale)", desc: "Reach Feather from anywhere, no port forwarding" },
  { id: "kvm", title: "Virtual machines (KVM)", desc: "Run Linux & Windows VMs · ~200 MB RAM" },
  { id: "gpu", title: "GPU acceleration", desc: "Hardware video transcoding for media apps" },
  { id: "kiosk", title: "Local screen (kiosk)", desc: "Show the dashboard on an attached monitor" },
];

export function StepFeatures({
  hw,
  plan,
  validation,
  onChangePlan,
}: {
  hw: HardwareReport | null;
  plan: InstallPlan;
  validation: PlanValidation | null;
  onChangePlan: (next: InstallPlan) => void;
}) {
  function toggleProfile(id: string) {
    if (id === "minimal") {
      onChangePlan({ ...plan, profiles: ["minimal"], modules: ["core"] });
      return;
    }
    const nextProfiles = plan.profiles.includes(id)
      ? plan.profiles.filter((x) => x !== id)
      : [...plan.profiles.filter((x) => x !== "minimal"), id];

    const needed = new Set<string>(["core"]);
    for (const p of PROFILES) {
      if (nextProfiles.includes(p.id)) {
        for (const m of p.modules) needed.add(m);
      }
    }
    onChangePlan({ ...plan, profiles: nextProfiles, modules: Array.from(needed) });
  }

  function toggleModule(id: string, on: boolean) {
    const next = on
      ? Array.from(new Set(["core", ...plan.modules, id]))
      : plan.modules.filter((m) => m !== id);
    onChangePlan({ ...plan, modules: next });
  }

  const totalRamMb = hw ? Math.round(hw.memory.totalBytes / (1024 * 1024)) : 0;
  const estRamMb = validation?.footprint.idleRamMb ?? 400;
  const estDiskMb = validation?.footprint.diskUsageMb ?? 3200;

  return (
    <div className="flex flex-col gap-5">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        {PROFILES.map((p) => {
          const on = plan.profiles.includes(p.id);
          return (
            <button
              key={p.id}
              type="button"
              role="checkbox"
              aria-checked={on}
              onClick={() => toggleProfile(p.id)}
              className={`card flex flex-col items-start gap-1.5 p-4 text-left transition-colors ${
                on ? "border-ink bg-subtle" : "hover:border-ink/30"
              } ${p.id === "minimal" ? "border-dashed" : ""}`}
            >
              <div className="flex w-full items-center justify-between">
                <span className="text-[15px] font-semibold">{p.title}</span>
                <span
                  className={`flex size-5 items-center justify-center rounded-md border text-xs font-bold ${
                    on ? "border-ink bg-ink text-white" : "border-line"
                  }`}
                >
                  {on ? "✓" : ""}
                </span>
              </div>
              <span className="text-xs text-muted">{p.desc}</span>
            </button>
          );
        })}
      </div>

      <section className="card">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="font-display text-base font-bold">Features to install</h2>
          <span className="text-xs text-muted">Optional sysext modules · can be added or removed later</span>
        </div>
        <div className="mt-3 grid grid-cols-1 gap-x-8 divide-y divide-line-soft md:grid-cols-2">
          <div className="flex items-center gap-3 py-3">
            <div className="flex-1">
              <div className="text-sm font-semibold">Feather core</div>
              <div className="text-xs text-muted">Web desktop, files, storage, updates, recovery</div>
            </div>
            <span className="chip bg-slate-soft text-body">Always on</span>
          </div>
          {MODULES.map((m) => {
            const on = plan.modules.includes(m.id);
            return (
              <div key={m.id} className="flex items-center gap-3 py-3">
                <div className="flex-1">
                  <div className="text-sm font-semibold">{m.title}</div>
                  <div className="text-xs text-muted">{m.desc}</div>
                </div>
                <Switch checked={on} onChange={(v) => toggleModule(m.id, v)} label={m.title} />
              </div>
            );
          })}
        </div>
      </section>

      <div className="grid grid-cols-1 gap-5 md:grid-cols-2">
        <section className="card">
          <h2 className="font-display text-base font-bold">Estimated footprint</h2>
          <p className="mt-1 text-xs text-muted">Reference-hardware estimate — actual usage varies.</p>
          <div className="mt-4 flex flex-col gap-3 text-[13px]">
            <div className="flex justify-between">
              <span className="text-muted">Memory when idle (estimate)</span>
              <strong>
                ≈ {(estRamMb / 1024).toFixed(1)} GB
                {totalRamMb > 0 ? ` of ${(totalRamMb / 1024).toFixed(0)} GB` : ""}
              </strong>
            </div>
            <div className="flex justify-between">
              <span className="text-muted">System disk (estimate)</span>
              <strong>≈ {(estDiskMb / 1024).toFixed(1)} GB</strong>
            </div>
            <div className="flex justify-between">
              <span className="text-muted">Download during install</span>
              <strong>0 MB · offline image</strong>
            </div>
          </div>
        </section>

        <section className="card">
          <h2 className="font-display text-base font-bold">Suggested apps</h2>
          <p className="mt-1 text-xs text-muted">Installed after first boot only if you approve them.</p>
          <div className="mt-3 flex flex-wrap gap-2">
            {(validation?.footprint.suggestedApps ?? []).length > 0 ? (
              validation!.footprint.suggestedApps.map((app) => (
                <span key={app} className="chip bg-violet-soft text-violet">
                  {app}
                </span>
              ))
            ) : (
              <span className="text-xs text-muted">None selected for Minimal profile.</span>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 7: Data Storage (Install06Storage)
// ---------------------------------------------------------------------------

export function StepDataStorage({
  disks,
  plan,
  onChangePlan,
}: {
  disks: DiskInventory | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
}) {
  const pools = disks?.importablePools ?? [];
  const dataCandidates =
    disks?.disks.filter(
      (d) =>
        d.role === "candidate" &&
        (d.disk.byId ?? d.disk.path) !== plan.systemDisk.byId,
    ) ?? [];

  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-[1.4fr_1fr]">
      <section className="card flex flex-col gap-3 p-4" role="radiogroup" aria-label="Data storage">
        <div className="flex items-center justify-between px-2 py-1">
          <h2 className="font-display text-base font-bold">Choose how to store files</h2>
          <span className="text-xs text-muted">
            {pools.length} pool(s) · {dataCandidates.length} spare disk(s)
          </span>
        </div>

        {pools.map((pool) => {
          const active = plan.dataStorage.mode === "import_pool" && plan.dataStorage.name === pool.name;
          return (
            <button
              key={pool.name}
              type="button"
              onClick={() =>
                onChangePlan({
                  ...plan,
                  dataStorage: { mode: "import_pool", name: pool.name, read_only_initial: true },
                })
              }
              className={`rounded-2xl border p-4 text-left ${
                active ? "border-ink bg-subtle" : "border-line hover:border-ink/30"
              }`}
            >
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[15px] font-semibold">Import pool “{pool.name}”</span>
                <span className="chip bg-teal-soft text-teal">Recommended</span>
                <span className="chip bg-green-soft text-green-ink">{pool.state}</span>
              </div>
              <div className="mt-1 text-xs text-muted">
                {pool.disks.length} member disk(s) · imported read-only until confirmed after first boot
              </div>
            </button>
          );
        })}

        {dataCandidates.length > 0 && (
          <div
            className={`rounded-2xl border p-4 ${
              plan.dataStorage.mode === "create_pool" ? "border-ink bg-subtle" : "border-line"
            }`}
          >
            <button
              type="button"
              className="flex w-full flex-wrap items-center gap-2 text-left"
              onClick={() =>
                onChangePlan({
                  ...plan,
                  dataStorage: {
                    mode: "create_pool",
                    name: "tank",
                    goal: "balanced",
                    disk_by_ids: dataCandidates.map((d) => d.disk.byId ?? d.disk.path),
                  },
                })
              }
            >
              <span className="text-[15px] font-semibold">Create a new ZFS pool</span>
              <span className="chip bg-rose-soft text-rose">
                Erases {dataCandidates.length} spare data disk(s)
              </span>
            </button>

            {plan.dataStorage.mode === "create_pool" && (
              <div className="mt-3 grid grid-cols-3 gap-2">
                {(
                  [
                    { id: "most_space", label: "Most space", hint: "No disk can fail" },
                    { id: "balanced", label: "Balanced", hint: "1 disk can fail" },
                    { id: "safest", label: "Safest", hint: "2 disks can fail" },
                  ] as const
                ).map((g) => (
                  <button
                    key={g.id}
                    type="button"
                    onClick={() =>
                      onChangePlan({
                        ...plan,
                        dataStorage: { ...plan.dataStorage, goal: g.id } as InstallPlan["dataStorage"],
                      })
                    }
                    className={`rounded-xl border p-2.5 text-left ${
                      plan.dataStorage.mode === "create_pool" && plan.dataStorage.goal === g.id
                        ? "border-ink bg-surface"
                        : "border-line bg-white/60"
                    }`}
                  >
                    <div className="text-xs font-semibold">{g.label}</div>
                    <div className="text-[11px] text-muted">{g.hint}</div>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}

        <button
          type="button"
          onClick={() => onChangePlan({ ...plan, dataStorage: { mode: "defer" } })}
          className={`rounded-2xl border p-4 text-left ${
            plan.dataStorage.mode === "defer" ? "border-ink bg-subtle" : "border-line hover:border-ink/30"
          }`}
        >
          <div className="text-[15px] font-semibold">Set up storage later</div>
          <div className="mt-1 text-xs text-muted">
            Use the system disk for now. You can create or import pools from Storage at any time.
          </div>
        </button>
      </section>

      <aside className="flex flex-col gap-4">
        <section className="card flex-1">
          <h2 className="font-display text-base font-bold">Data safety</h2>
          <p className="mt-2 text-sm leading-relaxed text-muted">
            Existing data pools are never formatted automatically. When importing an existing ZFS pool, Feather mounts
            it read-only on first boot until you verify everything looks right.
          </p>
        </section>

        <section className="card border-amber/30 bg-amber-soft text-[13px] text-amber-ink">
          <strong>Redundancy is not a backup.</strong> RAID/mirrors protect against a drive failing, not against
          deletion, ransomware or fire. Feather will offer to configure backups after installation.
        </section>
      </aside>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 8: Network (Install07Network)
// ---------------------------------------------------------------------------

export function StepNetwork({
  hw,
  netCheck,
  plan,
  onChangePlan,
  onRecheck,
}: {
  hw: HardwareReport | null;
  netCheck: NetworkCheckReport | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
  onRecheck: () => void;
}) {
  const n = plan.network;
  const setNet = (patch: Partial<typeof n>) => onChangePlan({ ...plan, network: { ...n, ...patch } });
  const ethernet = hw?.network.filter((i) => i.kind === "ethernet") ?? [];
  const wifi = hw?.network.filter((i) => i.kind === "wifi") ?? [];

  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-[1.4fr_1fr]">
      <div className="flex flex-col gap-4">
        <section className="card">
          <h2 className="font-display text-base font-bold">Server name</h2>
          <div className="mt-3.5 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
            <label className="field">
              <span>Hostname</span>
              <input
                type="text"
                value={n.hostname}
                onChange={(e) => setNet({ hostname: e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, "") })}
                placeholder="feather"
              />
            </label>
            <div className="field">
              <span>Find it on your network as</span>
              <div className="flex h-[46px] items-center rounded-[14px] border border-line bg-subtle px-4 font-semibold text-teal">
                {n.hostname || "feather"}.local
              </div>
            </div>
          </div>
          <p className="mt-2.5 text-xs text-muted">
            Lower-case letters, numbers and dashes. Also advertised via mDNS (Avahi).
          </p>
        </section>

        <section className="card flex-1">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="font-display text-base font-bold">Network interface</h2>
            {ethernet[0] && (
              <select
                className="h-9 rounded-full border border-line bg-subtle px-3 text-xs font-semibold"
                value={n.interface ?? ethernet[0].name}
                onChange={(e) => setNet({ interface: e.target.value })}
              >
                {ethernet.map((i) => (
                  <option key={i.name} value={i.name}>
                    {i.name} {i.linkUp ? "(connected)" : "(no link)"}
                  </option>
                ))}
              </select>
            )}
          </div>

          <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
            <div className="seg">
              <button
                type="button"
                aria-pressed={n.mode === "dhcp"}
                onClick={() => setNet({ mode: "dhcp" })}
              >
                Automatic (DHCP)
              </button>
              <button
                type="button"
                aria-pressed={n.mode === "static"}
                onClick={() => setNet({ mode: "static" })}
              >
                Static address
              </button>
            </div>
            <span className="text-xs text-muted">Tip: DHCP reservation in your router is easiest</span>
          </div>

          {n.mode === "static" && (
            <div className="mt-4 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
              <label className="field">
                <span>IPv4 address / prefix</span>
                <input
                  type="text"
                  className="font-mono"
                  value={n.addressCidr ?? ""}
                  onChange={(e) => setNet({ addressCidr: e.target.value })}
                  placeholder="192.168.1.42/24"
                />
              </label>
              <label className="field">
                <span>Gateway</span>
                <input
                  type="text"
                  className="font-mono"
                  value={n.gateway ?? ""}
                  onChange={(e) => setNet({ gateway: e.target.value })}
                  placeholder="192.168.1.1"
                />
              </label>
              <label className="field sm:col-span-2">
                <span>DNS servers (comma-separated)</span>
                <input
                  type="text"
                  className="font-mono"
                  value={n.dns.join(", ")}
                  onChange={(e) =>
                    setNet({
                      dns: e.target.value
                        .split(",")
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                  placeholder="1.1.1.1, 9.9.9.9"
                />
              </label>
            </div>
          )}
        </section>
      </div>

      <aside className="flex flex-col gap-4">
        <section className="card">
          <div className="flex items-center justify-between">
            <h2 className="font-display text-base font-bold">Connection check</h2>
            <button type="button" className="text-xs font-semibold text-teal" onClick={onRecheck}>
              Run again
            </button>
          </div>
          <div className="mt-2.5 divide-y divide-line-soft text-[13px]">
            {(netCheck?.items ?? []).map((item) => (
              <div key={item.id} className="flex items-center gap-2.5 py-2">
                <span
                  className={`flex size-5 flex-none items-center justify-center rounded-full text-[11px] font-bold ${
                    item.ok ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"
                  }`}
                >
                  {item.ok ? "✓" : "!"}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="font-medium">{item.label}</div>
                  <div className="truncate text-xs text-muted">{item.detail}</div>
                </div>
                {item.latencyMs !== null && <span className="font-mono text-xs text-muted">{item.latencyMs} ms</span>}
              </div>
            ))}
          </div>
        </section>

        {wifi.length > 0 && (
          <section className="card text-[13px]">
            <strong>Wi-Fi also found ({wifi.map((w) => w.name).join(", ")})</strong>
            <p className="mt-1 text-muted">Usable after install. Ethernet is more reliable for a server.</p>
          </section>
        )}

        <section className="card flex-1 text-[13px]">
          <strong>Network changes are safe.</strong>
          <p className="mt-1 text-muted">
            After install, any IP change must be confirmed within 2 minutes or Feather rolls it back automatically.
          </p>
        </section>
      </aside>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 9: Account & Security (Install08Account)
// ---------------------------------------------------------------------------

export function StepAccountSecurity({
  hw,
  plan,
  onChangePlan,
}: {
  hw: HardwareReport | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
}) {
  const a = plan.account;
  const [confirmPw, setConfirmPw] = useState(a.password ?? "");
  const [showPw, setShowPw] = useState(false);

  const setAcc = (patch: Partial<typeof a>) => onChangePlan({ ...plan, account: { ...a, ...patch } });
  const pw = a.password ?? "";
  const score =
    pw.length >= 16 ? 4 : pw.length >= 12 ? 3 : pw.length >= 10 ? 2 : pw.length > 0 ? 1 : 0;
  const matches = pw.length > 0 && pw === confirmPw;
  const hasTpm = Boolean(hw?.firmware.tpmVersion);

  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-[1.3fr_1fr]">
      <section className="card flex flex-col gap-4">
        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <label className="field">
            <span>Your name</span>
            <input
              type="text"
              value={a.displayName}
              onChange={(e) => setAcc({ displayName: e.target.value })}
              placeholder="Alex Morgan"
            />
          </label>
          <label className="field">
            <span>Username</span>
            <input
              type="text"
              className="font-mono"
              value={a.username}
              onChange={(e) => setAcc({ username: e.target.value.toLowerCase().replace(/[^a-z0-9_-]/g, "") })}
              placeholder="alex"
            />
          </label>
        </div>

        <div className="field">
          <div className="flex items-center justify-between">
            <span>Password (minimum 10 characters)</span>
            <button type="button" className="text-xs font-semibold text-teal" onClick={() => setShowPw((s) => !s)}>
              {showPw ? "Hide" : "Show"}
            </button>
          </div>
          <input
            type={showPw ? "text" : "password"}
            value={pw}
            onChange={(e) => setAcc({ password: e.target.value })}
            placeholder="Use a strong passphrase"
          />
          <div className="mt-1 grid grid-cols-4 gap-1">
            {[1, 2, 3, 4].map((bar) => (
              <span
                key={bar}
                className={`h-1.5 rounded-full ${
                  bar <= score ? (score >= 3 ? "bg-green" : "bg-amber") : "bg-slate-soft"
                }`}
              />
            ))}
          </div>
        </div>

        <label className="field">
          <div className="flex items-center justify-between">
            <span>Confirm password</span>
            {confirmPw.length > 0 && (
              <span className={`chip ${matches ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
                {matches ? "Match" : "Does not match"}
              </span>
            )}
          </div>
          <input
            type={showPw ? "text" : "password"}
            value={confirmPw}
            onChange={(e) => setConfirmPw(e.target.value)}
            placeholder="Repeat password"
          />
        </label>

        <div className="divide-y divide-line-soft border-t border-line-soft pt-2">
          <div className="flex items-center gap-3 py-3">
            <div className="flex-1">
              <div className="text-sm font-semibold">Add a passkey</div>
              <div className="text-xs text-muted">Prompt to register Touch ID / Windows Hello after first boot</div>
            </div>
            <Switch
              checked={a.enablePasskeyOobe}
              onChange={(v) => setAcc({ enablePasskeyOobe: v })}
              label="Passkey"
            />
          </div>
          <div className="flex items-center gap-3 py-3">
            <div className="flex-1">
              <div className="text-sm font-semibold">Two-step sign in (TOTP)</div>
              <div className="text-xs text-muted">Authenticator app codes · configured after first boot</div>
            </div>
            <Switch checked={a.enableTotpOobe} onChange={(v) => setAcc({ enableTotpOobe: v })} label="Two-step" />
          </div>
          <div className="py-3">
            <div className="flex items-center gap-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">SSH access (key only)</div>
                <div className="text-xs text-muted">Password SSH login is disabled</div>
              </div>
              <Switch checked={a.enableSsh} onChange={(v) => setAcc({ enableSsh: v })} label="SSH access" />
            </div>
            {a.enableSsh && (
              <textarea
                rows={3}
                className="code-editor mt-2.5 min-h-[84px]"
                placeholder="ssh-ed25519 AAAA... user@host"
                value={a.sshAuthorizedKeys.join("\n")}
                onChange={(e) =>
                  setAcc({
                    sshAuthorizedKeys: e.target.value
                      .split("\n")
                      .map((l) => l.trim())
                      .filter(Boolean),
                  })
                }
              />
            )}
          </div>
        </div>
      </section>

      <aside className="flex flex-col gap-4">
        <section className="card flex-1">
          <div className="flex items-center gap-3">
            <div className="flex-1">
              <div className="text-[15px] font-semibold">Encrypt the system disk</div>
              <div className="text-xs text-muted">
                LUKS2 {hasTpm ? "· unlocks automatically with TPM 2.0" : "· unlocks with recovery key"}
              </div>
            </div>
            <Switch
              checked={plan.systemDisk.encryptLuks2}
              onChange={(v) =>
                onChangePlan({
                  ...plan,
                  systemDisk: { ...plan.systemDisk, encryptLuks2: v, enrollTpm2: v && hasTpm },
                })
              }
              label="Encrypt system disk"
            />
          </div>
          <div className="mt-4 rounded-2xl bg-subtle p-3.5">
            <div className="text-[11px] font-semibold tracking-wider text-muted uppercase">Recovery key</div>
            <div className="mt-1.5 font-mono text-xs font-semibold">
              Generated during install · 8 groups of 6 digits · shown once
            </div>
            <div className="mt-1 text-xs text-muted">
              Needed if the motherboard or TPM is replaced. Feather cannot recover it for you.
            </div>
          </div>
          <div className="mt-3 flex flex-wrap gap-2">
            <span className={`chip ${hasTpm ? "bg-green-soft text-green-ink" : "bg-slate-soft text-body"}`}>
              {hasTpm ? `TPM ${hw?.firmware.tpmVersion} found` : "No TPM 2.0"}
            </span>
            <span className="chip bg-slate-soft text-body">LUKS2 AES-XTS</span>
          </div>
        </section>

        <section className="card">
          <h2 className="font-display text-base font-bold">Privacy & updates</h2>
          <div className="mt-2 divide-y divide-line-soft">
            <div className="flex items-center gap-3 py-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">Anonymous usage stats</div>
                <div className="text-xs text-muted">Off by default. Nothing is sent unless you opt in.</div>
              </div>
              <Switch
                checked={a.telemetryOptIn}
                onChange={(v) => setAcc({ telemetryOptIn: v })}
                label="Usage stats"
              />
            </div>
            <div className="flex items-center gap-3 py-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">Automatic security updates</div>
                <div className="text-xs text-muted">Staged to the spare A/B slot, applied on next reboot</div>
              </div>
              <Switch
                checked={a.autoSecurityUpdates}
                onChange={(v) => setAcc({ autoSecurityUpdates: v })}
                label="Automatic security updates"
              />
            </div>
          </div>
        </section>
      </aside>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 10: Review & Install (Install09Review)
// ---------------------------------------------------------------------------

export function StepReview({
  plan,
  validation,
  confirmLast4,
  onChangeConfirm,
  onEditStep,
  error,
}: {
  plan: InstallPlan;
  validation: PlanValidation | null;
  confirmLast4: string;
  onChangeConfirm: (v: string) => void;
  onEditStep: (step: number) => void;
  error: string | null;
}) {
  const expected = validation?.serialLast4 ?? "";
  const matches = expected.length > 0 && confirmLast4.trim().toUpperCase() === expected.toUpperCase();

  return (
    <div className="flex flex-col gap-5">
      {validation && validation.errors.length > 0 && (
        <section className="card border-rose/30 bg-rose-soft text-rose">
          <div className="font-display text-sm font-bold">Fix these items before installing</div>
          <ul className="mt-2 list-disc space-y-1 pl-5 text-xs">
            {validation.errors.map((e, i) => (
              <li key={i}>{e}</li>
            ))}
          </ul>
        </section>
      )}

      {error && (
        <section className="card border-rose/30 bg-rose-soft text-xs font-medium text-rose">
          {error}
        </section>
      )}

      <div className="grid grid-cols-1 gap-3.5 md:grid-cols-3">
        <section className="card border-rose/30 bg-rose-soft">
          <span className="chip bg-surface text-rose">Erased</span>
          <div className="mt-3 font-semibold text-rose">
            {plan.systemDisk.model || plan.systemDisk.byId || "No system disk selected"}
          </div>
          <div className="mt-1 font-mono text-xs text-rose">
            {plan.systemDisk.serial || "Missing serial"}
          </div>
        </section>

        <section className="card border-green/30 bg-green-soft">
          <span className="chip bg-surface text-green-ink">Data storage</span>
          <div className="mt-3 font-semibold text-green-ink">
            {plan.dataStorage.mode === "import_pool"
              ? `Import pool “${plan.dataStorage.name}”`
              : plan.dataStorage.mode === "create_pool"
                ? `Create pool “${plan.dataStorage.name}”`
                : "Set up later"}
          </div>
          <div className="mt-1 text-xs text-green-ink">
            {plan.dataStorage.mode === "import_pool"
              ? "Read-only until confirmed after first boot"
              : "Data drives are never formatted silently"}
          </div>
        </section>

        <section className="card bg-subtle">
          <span className="chip bg-slate-soft text-body">Not touched</span>
          <div className="mt-3 font-semibold">All other drives & installer USB</div>
          <div className="mt-1 text-xs text-muted">Other operating systems stay bootable from firmware.</div>
        </section>
      </div>

      <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-2">
        <section className="card">
          <div className="flex items-center justify-between">
            <h2 className="font-display text-base font-bold">Summary</h2>
            <button type="button" className="text-xs font-semibold text-teal" onClick={() => onEditStep(2)}>
              Edit
            </button>
          </div>
          <div className="mt-2.5 divide-y divide-line-soft text-[13px]">
            <Kv k="Install type" v={plan.installType.replace(/_/g, " ")} />
            <Kv
              k="Power"
              v={[
                plan.power.lidClosedKeepRunning && "Lid-closed",
                plan.power.neverSleep && "Never sleep",
                plan.power.batteryAsUps && `Battery UPS (${plan.power.batteryShutdownPercent}%)`,
                plan.power.watchdogEnabled && "Watchdog",
              ]
                .filter(Boolean)
                .join(", ")}
            />
            <Kv k="Profiles" v={plan.profiles.join(", ") || "Minimal"} />
            <Kv k="Modules" v={plan.modules.join(", ")} />
            <Kv k="Server name" v={`${plan.network.hostname}.local (${plan.network.mode.toUpperCase()})`} />
            <Kv k="Administrator" v={plan.account.username || "Not set"} />
            <Kv
              k="Encryption"
              v={plan.systemDisk.encryptLuks2 ? (plan.systemDisk.enrollTpm2 ? "LUKS2 + TPM 2.0" : "LUKS2") : "Off"}
            />
            <Kv k="Time zone" v={plan.locale.timezone} />
          </div>
        </section>

        <section className="card flex flex-col justify-between gap-4">
          <div>
            <h2 className="font-display text-base font-bold">System disk layout</h2>
            <div className="mt-3 rounded-2xl bg-ink p-3.5 font-mono text-[11.5px] leading-7 text-[#D9DCD4]">
              {(validation?.partitions ?? []).map((pt) => (
                <div key={pt.number}>
                  p{pt.number} {fmtGiB(pt.sizeBytes).padEnd(8)} {pt.fstype.padEnd(11)} {pt.mountpoint}
                </div>
              ))}
            </div>
          </div>

          <div className="border-t border-line-soft pt-4">
            <label className="field">
              <span>
                To confirm, type the last 4 characters of the disk serial{" "}
                <code className="rounded bg-slate-soft px-1.5 py-0.5 font-mono text-xs text-ink">
                  {expected || "----"}
                </code>
              </span>
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  className="flex-1 font-mono text-base font-semibold uppercase"
                  value={confirmLast4}
                  onChange={(e) => onChangeConfirm(e.target.value)}
                  placeholder={expected || "Last 4 chars"}
                />
                {matches && <span className="chip bg-green-soft text-green-ink">Matches</span>}
              </div>
            </label>
          </div>
        </section>
      </div>
    </div>
  );
}

function Kv({ k, v }: { k: string; v: string }) {
  return (
    <div className="flex justify-between gap-3 py-2">
      <span className="text-muted">{k}</span>
      <strong className="text-right">{v}</strong>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Real 16-Stage Progress Screen (Install10Progress)
// ---------------------------------------------------------------------------

export function StepProgress({
  snap,
  onCancel,
  onBackToReview,
}: {
  snap: InstallSnapshot;
  onCancel: () => void;
  onBackToReview: () => void;
}) {
  const cur = snap.stages[snap.currentStage];
  return (
    <div className="min-h-screen bg-ground px-5 py-8 text-ink">
      <div className="mx-auto max-w-[1160px]">
        <div className="flex flex-wrap items-end justify-between gap-4">
          <div>
            <h1 className="font-display text-[32px] font-extrabold tracking-tight">
              {snap.status === "failed"
                ? "Installation failed"
                : snap.status === "cancelled"
                  ? "Installation cancelled"
                  : "Installing Feather OS"}
            </h1>
            <p className="mt-1 text-[15px] text-muted">
              {cur ? `${cur.label} · stage ${cur.index + 1} of ${snap.stages.length}` : "Preparing"}
            </p>
          </div>
          <div className="text-right">
            <div className="font-display text-[40px] leading-none font-extrabold">{snap.overallPercent}%</div>
            <div className="mt-1 text-xs text-muted capitalize">{snap.status}</div>
          </div>
        </div>

        <div className="mt-4 h-2.5 overflow-hidden rounded-full bg-slate-soft">
          <div
            className={`h-full rounded-full transition-all duration-300 ${
              snap.status === "failed" ? "bg-rose" : "bg-teal"
            }`}
            style={{ width: `${snap.overallPercent}%` }}
          />
        </div>

        <div className="mt-2 flex flex-wrap justify-between gap-2 text-xs text-muted">
          <span className="font-mono">
            {snap.bytes
              ? `${fmtGiB(snap.bytes.bytesWritten)} of ${fmtGiB(snap.bytes.bytesTotal)} written · ${fmtGiB(snap.bytes.bytesPerSec)}/s`
              : "Real I/O progress appears while writing images"}
          </span>
          <span>Safe to close this browser — install continues on the server</span>
        </div>

        {snap.error && (
          <div className="card mt-5 border-rose/30 bg-rose-soft text-sm font-medium text-rose">
            {snap.error}
          </div>
        )}

        <div className="mt-6 grid grid-cols-1 items-start gap-5 lg:grid-cols-[0.9fr_1.3fr]">
          <section className="card divide-y divide-line-soft py-3">
            {snap.stages.map((st) => (
              <div key={st.id} className="flex items-center gap-3 py-2 text-[13px]">
                <span
                  className={`flex size-5 flex-none items-center justify-center rounded-full text-[11px] font-bold ${
                    st.state === "done"
                      ? "bg-teal text-white"
                      : st.state === "running"
                        ? "bg-ink text-white"
                        : st.state === "failed"
                          ? "bg-rose text-white"
                          : "bg-slate-soft text-muted"
                  }`}
                >
                  {st.state === "done"
                    ? "✓"
                    : st.state === "failed"
                      ? "×"
                      : st.state === "skipped"
                        ? "–"
                        : st.index + 1}
                </span>
                <span className={`flex-1 ${st.state === "pending" ? "text-muted" : "font-medium text-ink"}`}>
                  {st.label}
                </span>
                {st.elapsedSecs !== null && <span className="font-mono text-xs text-muted">{st.elapsedSecs}s</span>}
              </div>
            ))}
          </section>

          <div className="flex flex-col gap-4">
            <section className="overflow-hidden rounded-[22px] border border-ink bg-ink text-[#D9DCD4]">
              <div className="flex items-center justify-between border-b border-[#2A2D34] px-4 py-3 text-xs font-semibold text-white">
                <span>Install log</span>
                <button
                  type="button"
                  className="text-xs text-[#9EA3AC] hover:text-white"
                  onClick={() =>
                    void navigator.clipboard.writeText(snap.logs.map((l) => `${l.ts} ${l.text}`).join("\n"))
                  }
                >
                  Copy
                </button>
              </div>
              <div className="h-[380px] overflow-auto p-4 font-mono text-[11.5px] leading-6">
                {snap.logs.length === 0 ? (
                  <div className="text-[#6B7078]">Waiting for stage output…</div>
                ) : (
                  snap.logs.map((l, i) => (
                    <div key={i} className={l.level === "error" ? "text-[#F29CB0]" : l.level === "ok" ? "text-[#7FD1A8]" : ""}>
                      <span className="mr-2 text-[#6B7078]">{l.ts}</span>
                      {l.text}
                    </div>
                  ))
                )}
              </div>
            </section>

            <section className="card flex flex-wrap items-center justify-between gap-3">
              <div className="text-xs text-muted">
                Your data disks are never opened for writing.
              </div>
              <div className="flex gap-2">
                {snap.status === "running" ? (
                  <button type="button" className="btn btn-secondary btn-sm" onClick={onCancel}>
                    Cancel install
                  </button>
                ) : (
                  <button type="button" className="btn btn-secondary btn-sm" onClick={onBackToReview}>
                    Back to review
                  </button>
                )}
              </div>
            </section>
          </div>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Install Done Screen (Install11Done)
// ---------------------------------------------------------------------------

export function StepDone({ snap }: { snap: InstallSnapshot }) {
  const res = snap.result;
  const [key, setKey] = useState<string | null>(null);
  const [confirmed, setConfirmed] = useState(res?.recoveryKeyConfirmed ?? true);
  const [rebootMsg, setRebootMsg] = useState<string | null>(null);

  if (!res) return null;

  async function reveal() {
    const r = await installerApi.recoveryKey();
    setKey(r.recoveryKey);
  }

  async function confirmKey() {
    await installerApi.confirmRecoveryKey();
    setConfirmed(true);
    setKey(null);
  }

  async function reboot() {
    try {
      await installerApi.reboot("reboot");
      setRebootMsg("Rebooting now — remove the installation USB stick.");
    } catch (e) {
      setRebootMsg(e instanceof Error ? e.message : "Could not reboot");
    }
  }

  return (
    <div className="min-h-screen bg-ground px-5 py-10 text-ink">
      <div className="mx-auto max-w-[1080px]">
        <div className="flex flex-col items-center text-center">
          <span className="flex size-16 items-center justify-center rounded-[22px] bg-ink">
            <FeatherMark size={34} />
          </span>
          <h1 className="mt-5 font-display text-[32px] font-extrabold tracking-tight">Feather OS is installed</h1>
          <p className="mt-2 max-w-xl text-[15px] text-muted">
            Remove the installation USB stick and restart. On first boot, open the address below from any browser.
          </p>
        </div>

        <div className="mt-8 grid grid-cols-1 gap-4 md:grid-cols-3">
          <section className="card flex flex-col items-center text-center">
            <img
              src={`/api/installer/qr.svg?target=${encodeURIComponent(res.localUrl)}`}
              alt="QR code for installed server"
              className="size-32 rounded-xl border border-line bg-surface p-1.5"
            />
            <div className="mt-3 font-semibold">Scan with your phone</div>
            <div className="text-xs text-muted">Opens the sign-in page</div>
          </section>

          <section className="card">
            <div className="font-semibold">Open Feather at</div>
            <div className="mt-3 flex flex-col gap-2">
              <div className="rounded-xl bg-teal-soft px-3.5 py-2.5 text-base font-bold text-teal">
                {res.localUrl}
              </div>
              {res.ipUrl && <div className="rounded-xl bg-subtle px-3.5 py-2.5 font-mono text-sm">{res.ipUrl}</div>}
            </div>
            <div className="mt-3 border-t border-line-soft pt-3">
              <div className="text-xs text-muted">TLS certificate SHA-256</div>
              <div className="mt-1 break-all font-mono text-[11px]">{res.certFingerprintSha256}</div>
            </div>
          </section>

          <section className="card border-amber/30 bg-amber-soft">
            <div className="font-semibold text-amber-ink">
              {res.hasRecoveryKey ? "Save your recovery key" : "System encryption"}
            </div>
            {res.hasRecoveryKey ? (
              <>
                <div className="mt-3 rounded-xl bg-surface p-3 text-center font-mono text-xs font-semibold break-all">
                  {key ?? "●●●●●●-●●●●●●-●●●●●●-●●●●●●-●●●●●●-●●●●●●-●●●●●●-●●●●●●"}
                </div>
                <div className="mt-3 flex flex-wrap gap-2">
                  {!key && (
                    <button type="button" className="btn btn-secondary btn-sm" onClick={() => void reveal()}>
                      Reveal
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={confirmed}
                    onClick={() => void confirmKey()}
                  >
                    {confirmed ? "Saved ✓" : "I stored it safely"}
                  </button>
                </div>
              </>
            ) : (
              <p className="mt-2 text-xs text-amber-ink">
                Disk encryption was not enabled. Report saved to <code className="font-mono">{res.reportPath}</code>.
              </p>
            )}
          </section>
        </div>

        <div className="mt-8 flex flex-col items-center gap-3">
          <button type="button" className="btn" disabled={!confirmed} onClick={() => void reboot()}>
            Restart now
          </button>
          {rebootMsg && <div className="text-xs font-medium text-teal">{rebootMsg}</div>}
        </div>
      </div>
    </div>
  );
}

import { useState, type ChangeEvent } from "react";
import { FeatherMark } from "../../components/icons";
import { installerApi } from "../api";
import { fmtGiB, Switch, type A11yPrefs } from "../InstallerShell";
import type {
  DiskInventory,
  HardwareReport,
  InstallPlan,
  InstallType,
  InstallerStatus,
} from "../types";

// ---------------------------------------------------------------------------
// Headless Pairing Screen (Install12Headless)
// ---------------------------------------------------------------------------

export function HeadlessPair({
  lanUrl,
  onPaired,
}: {
  lanUrl: string;
  onPaired: () => void;
}) {
  const initialCode = new URLSearchParams(location.search).get("code") ?? "";
  const [code, setCode] = useState(initialCode);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit() {
    setBusy(true);
    setError(null);
    try {
      await installerApi.pair(code);
      onPaired();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Pairing failed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-h-screen items-center justify-center bg-ground px-5 py-10 text-ink">
      <div className="card w-full max-w-[460px] p-8">
        <div className="flex items-center gap-2.5">
          <span className="flex size-10 items-center justify-center rounded-full bg-ink">
            <FeatherMark size={22} />
          </span>
          <span className="font-display text-[17px] font-extrabold tracking-tight">Feather Installer</span>
          <span className="chip ml-auto bg-slate-soft text-body">{lanUrl.replace(/^https?:\/\//, "")}</span>
        </div>

        <h1 className="mt-6 font-display text-[22px] font-bold tracking-tight">
          Enter the code shown on the server
        </h1>
        <p className="mt-1.5 text-sm text-muted">
          This proves you are physically near the machine you are about to install.
        </p>

        <div className="mt-5">
          <label className="field">
            <span>6-digit pairing code or 4-word phrase</span>
            <input
              type="text"
              value={code}
              onChange={(e) => setCode(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && code.trim()) void submit();
              }}
              placeholder="482 916"
              autoFocus
              className="font-mono text-lg tracking-widest"
            />
          </label>
        </div>

        {error && (
          <div className="mt-4 rounded-2xl border border-rose/30 bg-rose-soft px-4 py-3 text-xs font-medium text-rose">
            {error}
          </div>
        )}

        <button
          type="button"
          className="btn mt-5 w-full"
          disabled={busy || !code.trim()}
          onClick={() => void submit()}
        >
          {busy ? "Verifying…" : "Pair and continue"}
        </button>

        <div className="mt-6 flex flex-col gap-2.5 border-t border-line-soft pt-5 text-[13px] text-muted">
          <div className="flex items-start gap-2.5">
            <span className="chip bg-teal-soft text-teal">1</span>
            <span>The connection stays local — nothing goes through the internet.</span>
          </div>
          <div className="flex items-start gap-2.5">
            <span className="chip bg-teal-soft text-teal">2</span>
            <span>After 5 wrong codes, pairing locks for 10 minutes.</span>
          </div>
          <div className="flex items-start gap-2.5">
            <span className="chip bg-teal-soft text-teal">3</span>
            <span>
              Prefer no screen at all? Put <code className="font-mono text-ink">feather-setup.toml</code> on the USB
              stick for an unattended install.
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 1: Welcome (Install01Welcome)
// ---------------------------------------------------------------------------

export function StepWelcome({
  status,
  plan,
  a11y,
  onChangePlan,
  onChangeA11y,
}: {
  status: InstallerStatus;
  plan: InstallPlan;
  a11y: A11yPrefs;
  onChangePlan: (next: InstallPlan) => void;
  onChangeA11y: (next: A11yPrefs) => void;
}) {
  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-12">
      <section className="card flex min-h-[420px] flex-col gap-5 p-8 xl:col-span-7">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <label className="field">
            <span>Language</span>
            <select
              className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px] text-ink outline-none focus:border-teal"
              value={plan.locale.language}
              onChange={(e) =>
                onChangePlan({ ...plan, locale: { ...plan.locale, language: e.target.value } })
              }
            >
              <option value="en_US.UTF-8">English (United States)</option>
              <option value="en_GB.UTF-8">English (United Kingdom)</option>
              <option value="de_DE.UTF-8">Deutsch</option>
              <option value="es_ES.UTF-8">Español</option>
              <option value="fr_FR.UTF-8">Français</option>
            </select>
          </label>
          <label className="field">
            <span>Keyboard layout</span>
            <select
              className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px] text-ink outline-none focus:border-teal"
              value={plan.locale.keyboard}
              onChange={(e) =>
                onChangePlan({ ...plan, locale: { ...plan.locale, keyboard: e.target.value } })
              }
            >
              <option value="us">English (US)</option>
              <option value="gb">English (UK)</option>
              <option value="de">German</option>
              <option value="es">Spanish</option>
              <option value="fr">French</option>
            </select>
          </label>
          <label className="field">
            <span>Region</span>
            <select
              className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px] text-ink outline-none focus:border-teal"
              value={plan.locale.region}
              onChange={(e) =>
                onChangePlan({ ...plan, locale: { ...plan.locale, region: e.target.value } })
              }
            >
              <option value="US">United States</option>
              <option value="GB">United Kingdom</option>
              <option value="DE">Germany</option>
              <option value="CA">Canada</option>
              <option value="AU">Australia</option>
            </select>
          </label>
          <label className="field">
            <span>Time zone</span>
            <input
              type="text"
              value={plan.locale.timezone}
              onChange={(e) =>
                onChangePlan({ ...plan, locale: { ...plan.locale, timezone: e.target.value } })
              }
              placeholder="America/Chicago"
            />
          </label>
        </div>

        <div className="mt-auto flex flex-wrap gap-2.5">
          <span className="chip h-8 bg-green-soft px-3 text-green-ink">✓ Works offline</span>
          <span className="chip h-8 bg-slate-soft px-3 text-body">No account or cloud required</span>
          <span
            className={`chip h-8 px-3 ${
              status.imageVerified ? "bg-teal-soft text-teal" : "bg-amber-soft text-amber-ink"
            }`}
          >
            {status.imageVerified ? "Signed installer payload verified" : "Installer payload verification unavailable"}
          </span>
        </div>
      </section>

      <div className="flex flex-col gap-5 xl:col-span-5">
        <section className="card">
          <h2 className="font-display text-base font-bold">Accessibility</h2>
          <div className="mt-2.5 divide-y divide-line-soft">
            <div className="flex items-center gap-3 py-2.5">
              <div className="flex-1">
                <div className="text-sm font-semibold">Larger text</div>
                <div className="text-xs text-muted">Scale the installer typography</div>
              </div>
              <Switch
                checked={a11y.largeText}
                onChange={(v) => onChangeA11y({ ...a11y, largeText: v })}
                label="Larger text"
              />
            </div>
            <div className="flex items-center gap-3 py-2.5">
              <div className="flex-1">
                <div className="text-sm font-semibold">High contrast</div>
                <div className="text-xs text-muted">Stronger borders and labels</div>
              </div>
              <Switch
                checked={a11y.highContrast}
                onChange={(v) => onChangeA11y({ ...a11y, highContrast: v })}
                label="High contrast"
              />
            </div>
            <div className="flex items-center gap-3 py-2.5">
              <div className="flex-1">
                <div className="text-sm font-semibold">Screen reader hints</div>
                <div className="text-xs text-muted">Live-region announcements (Orca compatible)</div>
              </div>
              <Switch
                checked={a11y.screenReader}
                onChange={(v) => onChangeA11y({ ...a11y, screenReader: v })}
                label="Screen reader"
              />
            </div>
          </div>
        </section>

        {status.pairing && (
          <section className="card flex items-center gap-4">
            <img
              src="/api/installer/qr.svg"
              alt="QR code to continue setup on another device"
              className="size-24 flex-none rounded-xl border border-line bg-surface p-1.5"
            />
            <div className="min-w-0">
              <h2 className="font-display text-base font-bold">Prefer your phone or laptop?</h2>
              <p className="mt-1 text-[13px] leading-relaxed text-muted">
                Scan the code, or open <strong className="text-ink">{status.lanUrl}</strong> and enter{" "}
                <span className="font-mono font-semibold text-ink">{status.pairing.codeFormatted}</span>.
              </p>
              <div className="mt-2 font-mono text-xs font-semibold tracking-wide text-teal">
                {status.pairing.phrase}
              </div>
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 2: Installation Type (Install02Type)
// ---------------------------------------------------------------------------

export function StepInstallType({
  status,
  disks,
  plan,
  onChangePlan,
  onImportedPlan,
}: {
  status: InstallerStatus;
  disks: DiskInventory | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
  onImportedPlan: (next: InstallPlan) => void;
}) {
  const [importErr, setImportErr] = useState<string | null>(null);

  const cards: { id: InstallType; title: string; badge?: string; desc: string }[] = [
    {
      id: "recommended",
      title: "Recommended",
      badge: "Best for most people",
      desc: "Safe A/B system layout on the disk Feather picks, with updates that roll back. Data disks stay untouched.",
    },
    {
      id: "custom",
      title: "Custom",
      desc: "Choose encryption, power behaviour, storage and exactly which modules are installed.",
    },
    {
      id: "minimal",
      title: "Minimal",
      desc: "Core system and web desktop only. Add apps, sharing or virtualization later. Uses ~220 MB RAM.",
    },
    {
      id: "unattended",
      title: "From a setup file",
      badge: status.unattendedFound ? "Manifest found" : undefined,
      desc: "Import a saved feather-setup.toml plan to repeat an identical installation.",
    },
  ];

  async function handleFile(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    setImportErr(null);
    try {
      const text = await file.text();
      const res = await installerApi.importSetupToml(text);
      onImportedPlan({ ...res.plan, installType: "unattended" });
    } catch (err) {
      setImportErr(err instanceof Error ? err.message : "Invalid feather-setup.toml");
    }
  }

  return (
    <div className="flex flex-col gap-5">
      <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 xl:grid-cols-4">
        {cards.map((c) => {
          const active = plan.installType === c.id;
          return (
            <button
              key={c.id}
              type="button"
              onClick={() => {
                const modules =
                  c.id === "minimal" ? ["core"] : plan.modules.length <= 1 ? ["core", "shares", "docker", "zfs"] : plan.modules;
                onChangePlan({ ...plan, installType: c.id, modules });
              }}
              className={`card flex flex-col items-start gap-2.5 text-left transition-all ${
                active ? "border-ink ring-2 ring-ink/10" : "hover:border-ink/30"
              }`}
            >
              <div className="flex w-full items-center justify-between gap-2">
                <span className="font-display text-[17px] font-bold">{c.title}</span>
                <span
                  className={`size-4 rounded-full border-2 ${
                    active ? "border-ink bg-ink shadow-[inset_0_0_0_3px_#fff]" : "border-line"
                  }`}
                />
              </div>
              {c.badge && <span className="chip bg-teal-soft text-teal">{c.badge}</span>}
              <p className="text-[13px] leading-relaxed text-muted">{c.desc}</p>
            </button>
          );
        })}
      </div>

      {plan.installType === "unattended" && (
        <section className="card flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 className="font-display text-base font-bold">Load feather-setup.toml</h2>
            <p className="mt-1 text-xs text-muted">
              {status.unattendedFound
                ? `Auto-loaded from ${status.unattendedFound}`
                : "Upload a saved setup manifest. Disk serials are still verified before writing."}
            </p>
          </div>
          <label className="btn btn-secondary btn-sm cursor-pointer">
            Choose setup file
            <input type="file" accept=".toml,text/plain" className="hidden" onChange={(e) => void handleFile(e)} />
          </label>
          {importErr && <div className="w-full text-xs font-medium text-rose">{importErr}</div>}
        </section>
      )}

      {disks?.existingFeather && (
        <section className="card flex flex-col gap-4">
          <div>
            <h2 className="font-display text-base font-bold">
              Existing Feather OS installation detected
            </h2>
            <p className="mt-1 text-xs text-muted">
              Found on {disks.existingFeather.diskModel ?? disks.existingFeather.diskName}
              {disks.existingFeather.diskSerial ? ` (${disks.existingFeather.diskSerial})` : ""}
            </p>
          </div>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            {(
              [
                {
                  id: "repair" as InstallType,
                  title: "Repair",
                  desc: "Replace system slot A/B. Settings, apps and data stay intact.",
                  danger: false,
                },
                {
                  id: "reinstall_keep_data" as InstallType,
                  title: "Reinstall, keep data",
                  desc: "Fresh system; exported settings and pools are reconnected.",
                  danger: false,
                },
                {
                  id: "factory_reset" as InstallType,
                  title: "Factory reset",
                  desc: "Start over. You choose what is erased on the review screen.",
                  danger: true,
                },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => onChangePlan({ ...plan, installType: opt.id })}
                className={`rounded-2xl border p-4 text-left transition-colors ${
                  plan.installType === opt.id
                    ? "border-ink bg-subtle"
                    : opt.danger
                      ? "border-rose/30 hover:bg-rose-soft/40"
                      : "border-line hover:bg-subtle"
                }`}
              >
                <div className={`font-display text-[15px] font-bold ${opt.danger ? "text-rose" : "text-ink"}`}>
                  {opt.title}
                </div>
                <div className="mt-1 text-xs leading-relaxed text-muted">{opt.desc}</div>
              </button>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 3: Hardware Check (Install03Hardware)
// ---------------------------------------------------------------------------

export function StepHardware({
  hw,
  disks,
}: {
  hw: HardwareReport | null;
  disks: DiskInventory | null;
}) {
  if (!hw) {
    return <div className="card text-sm text-muted">Probing hardware…</div>;
  }

  return (
    <div className="flex flex-col gap-5">
      {hw.notes.length > 0 && (
        <section className="card flex flex-col divide-y divide-line-soft p-5">
          {hw.notes.map((n, i) => (
            <div key={i} className={`flex items-start gap-3 ${i > 0 ? "pt-3" : ""} ${i < hw.notes.length - 1 ? "pb-3" : ""}`}>
              <span
                className={`flex size-6 flex-none items-center justify-center rounded-full text-xs font-bold ${
                  n.severity === "blocking"
                    ? "bg-rose-soft text-rose"
                    : n.severity === "warning"
                      ? "bg-amber-soft text-amber-ink"
                      : "bg-slate-soft text-body"
                }`}
              >
                {n.severity === "blocking" ? "×" : n.severity === "warning" ? "!" : "i"}
              </span>
              <div>
                <div className="text-sm font-semibold">{n.title}</div>
                <div className="mt-0.5 text-[13px] text-muted">{n.detail}</div>
              </div>
            </div>
          ))}
        </section>
      )}

      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
        <HwCard
          title="Processor"
          subtitle={hw.cpu.model}
          rows={[
            ["Cores / threads", `${hw.cpu.physicalCores} / ${hw.cpu.logicalThreads}`],
            ["Architecture", hw.cpu.architecture],
            ["Virtualization", hw.cpu.virtualization ?? "Not detected"],
            ["IOMMU", hw.cpu.iommu ? "Enabled" : "Not detected"],
          ]}
        />
        <HwCard
          title="Memory"
          subtitle={fmtGiB(hw.memory.totalBytes)}
          rows={[
            ["ECC", hw.memory.ecc === null ? "Unknown" : hw.memory.ecc ? "Yes" : "No"],
            ["Guidance", hw.memory.recommendation],
          ]}
        />
        <HwCard
          title="Graphics"
          subtitle={hw.gpus[0]?.name ?? "No GPU enumerated"}
          rows={
            hw.gpus.length > 0
              ? hw.gpus.map((g) => [g.name, g.hwTranscode ?? g.driver ?? "Detected"])
              : [["Acceleration", "Linux DRM devices appear when booted on the ISO"]]
          }
        />
        <HwCard
          title="Network"
          subtitle={`${hw.network.length} adapter(s)`}
          rows={
            hw.network.length > 0
              ? hw.network.map((n) => [
                  n.name,
                  `${n.kind} · ${n.linkUp ? (n.speedMbps ? `${n.speedMbps} Mbps` : "up") : "no link"}`,
                ])
              : [["Adapters", "Detected from Linux /sys/class/net on the ISO"]]
          }
        />
        <HwCard
          title="Firmware & security"
          subtitle={[hw.firmware.vendor, hw.firmware.version].filter(Boolean).join(" · ") || hw.firmware.bootMode.toUpperCase()}
          rows={[
            ["Boot mode", hw.firmware.bootMode.toUpperCase()],
            [
              "Secure Boot",
              hw.firmware.secureBoot === null ? "Unknown" : hw.firmware.secureBoot ? "On (MOK enroll for ZFS)" : "Off",
            ],
            ["TPM", hw.firmware.tpmVersion ?? "Not detected"],
          ]}
        />
        <HwCard
          title="Sensors & power"
          subtitle={hw.power.deviceLabel}
          rows={[
            ["Temperature sensors", `${hw.sensors.temperatureSensors} detected`],
            ["RAPL power", hw.sensors.raplPowerAvailable ? "Available" : "Not available"],
            ["UPS / battery", hw.power.hasBattery ? `Battery ${hw.power.batteryPercent ?? "?"}%` : hw.sensors.upsDetected ?? "None"],
          ]}
        />
      </div>

      <section className="card">
        <div className="flex items-center justify-between gap-2">
          <h2 className="font-display text-base font-bold">Storage found</h2>
          <span className="text-xs text-muted">Details on the next steps</span>
        </div>
        {disks && disks.disks.length > 0 ? (
          <div className="mt-3 flex flex-wrap gap-2">
            {disks.disks.map((d) => (
              <span
                key={d.disk.name}
                className={`chip h-8 px-3 ${
                  d.role === "protected_data"
                    ? "bg-violet-soft text-violet"
                    : d.role === "installer_media"
                      ? "bg-blue-soft text-blue"
                      : "bg-slate-soft text-body"
                }`}
              >
                {d.disk.model ?? d.disk.name} · {fmtGiB(d.disk.size)} · {d.disk.kind.toUpperCase()}
              </span>
            ))}
          </div>
        ) : (
          <p className="mt-2 text-xs text-muted">
            {disks?.note ?? "No block devices found on this host."}
          </p>
        )}
      </section>
    </div>
  );
}

function HwCard({ title, subtitle, rows }: { title: string; subtitle: string; rows: [string, string][] }) {
  return (
    <section className="card flex flex-col gap-3">
      <div>
        <div className="font-display text-[15px] font-bold">{title}</div>
        <div className="truncate text-xs text-muted">{subtitle}</div>
      </div>
      <div className="divide-y divide-line-soft text-[13px]">
        {rows.map(([k, v], i) => (
          <div key={i} className="flex justify-between gap-3 py-1.5">
            <span className="text-muted">{k}</span>
            <span className="text-right font-semibold">{v}</span>
          </div>
        ))}
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------
// Step 4: Power & Device (Install03bPower)
// ---------------------------------------------------------------------------

export function StepPowerDevice({
  hw,
  plan,
  onChangePlan,
}: {
  hw: HardwareReport | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
}) {
  const cap = hw?.power;
  const p = plan.power;
  const [biosOpen, setBiosOpen] = useState(false);
  const [autoMsg, setAutoMsg] = useState<string | null>(null);

  const setPower = (patch: Partial<typeof p>) =>
    onChangePlan({ ...plan, power: { ...p, ...patch } });

  async function turnOnAutoPower() {
    setAutoMsg(null);
    try {
      const res = await installerApi.enableAutoPowerOn(true);
      setPower({ autoPowerOn: res.verified });
      setAutoMsg(res.verified ? "Verified ON in firmware." : "Firmware did not confirm ON — check BIOS.");
    } catch (e) {
      setAutoMsg(e instanceof Error ? e.message : "Could not change firmware setting");
    }
  }

  const showLaptop = !cap || cap.deviceKind === "laptop" || cap.hasLidSwitch || cap.hasBattery;

  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-2">
      <div className="flex flex-col gap-4">
        <section className="card">
          <div className="flex items-center justify-between gap-2">
            <h2 className="font-display text-base font-bold">Always on</h2>
            {showLaptop && <span className="chip bg-teal-soft text-teal">Recommended for laptops</span>}
          </div>
          <div className="mt-2 divide-y divide-line-soft">
            {showLaptop && (
              <div className="flex items-center gap-3 py-3">
                <div className="flex-1">
                  <div className="text-sm font-semibold">Keep running when the lid is closed</div>
                  <div className="text-xs text-muted">The screen turns off; server services stay online</div>
                </div>
                <Switch
                  checked={p.lidClosedKeepRunning}
                  onChange={(v) => setPower({ lidClosedKeepRunning: v })}
                  label="Keep running with lid closed"
                />
              </div>
            )}
            <div className="flex items-center gap-3 py-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">Never sleep or hibernate</div>
                <div className="text-xs text-muted">Masks sleep/suspend targets and ignores short power-button taps</div>
              </div>
              <Switch checked={p.neverSleep} onChange={(v) => setPower({ neverSleep: v })} label="Never sleep" />
            </div>
            <div className="flex items-center gap-3 py-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">Turn the built-in screen off</div>
                <div className="text-xs text-muted">Blank console after 1 minute idle to save power</div>
              </div>
              <Switch
                checked={p.screenBlankSecs > 0}
                onChange={(v) => setPower({ screenBlankSecs: v ? 60 : 0 })}
                label="Screen off"
              />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3 py-3">
              <div>
                <div className="text-sm font-semibold">Performance</div>
                <div className="text-xs text-muted">CPU governor & energy profile</div>
              </div>
              <div className="seg">
                {(["quiet", "balanced", "fast"] as const).map((prof) => (
                  <button
                    key={prof}
                    type="button"
                    aria-pressed={p.performanceProfile === prof}
                    onClick={() => setPower({ performanceProfile: prof })}
                    className="capitalize"
                  >
                    {prof}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </section>

        <section className="card flex-1">
          <div className="flex items-center justify-between gap-2">
            <h2 className="font-display text-base font-bold">Power cuts</h2>
            <span className="text-xs text-muted">Come back cleanly after an outage</span>
          </div>
          <div className="mt-2 divide-y divide-line-soft">
            <div className="py-3">
              <div className="text-sm font-semibold">Turn on automatically when power returns</div>
              <div className="mt-0.5 text-xs text-muted">
                {cap?.autoPowerOn.status === "supported"
                  ? `Firmware (${cap.autoPowerOn.backend}): currently ${cap.autoPowerOn.enabled ? "ON" : "OFF"}`
                  : "Firmware (BIOS) setting — Feather never claims it is enabled unless read back."}
              </div>
              <div className="mt-2.5 flex flex-wrap gap-2">
                {cap?.autoPowerOn.status === "supported" && (
                  <button type="button" className="btn btn-sm" onClick={() => void turnOnAutoPower()}>
                    Turn on for me
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => setBiosOpen((o) => !o)}
                >
                  {biosOpen ? "Hide BIOS steps" : "Show BIOS steps"}
                </button>
              </div>
              {autoMsg && <div className="mt-2 text-xs font-medium text-teal">{autoMsg}</div>}
              {biosOpen && (
                <ol className="mt-3 list-decimal space-y-1 rounded-2xl bg-subtle p-3.5 pl-7 text-xs text-body">
                  {(cap?.autoPowerOn.status === "manual_bios"
                    ? cap.autoPowerOn.steps
                    : [
                        "Enter BIOS/UEFI setup at boot (F1/F2/Del).",
                        "Enable 'Power On with AC Attach' or 'Restore on AC Power Loss'.",
                        "Save and exit.",
                      ]
                  ).map((s, i) => (
                    <li key={i}>{s}</li>
                  ))}
                </ol>
              )}
            </div>

            {showLaptop && (
              <>
                <div className="flex items-center gap-3 py-3">
                  <div className="flex-1">
                    <div className="text-sm font-semibold">Use battery as a built-in UPS</div>
                    <div className="text-xs text-muted">
                      Clean shutdown at <strong>{p.batteryShutdownPercent}%</strong> — stops apps and syncs disks
                    </div>
                  </div>
                  <Switch
                    checked={p.batteryAsUps}
                    onChange={(v) => setPower({ batteryAsUps: v })}
                    label="Battery as UPS"
                  />
                </div>
                {(!cap || cap.chargeLimitSupported) && (
                  <div className="flex flex-wrap items-center justify-between gap-3 py-3">
                    <div>
                      <div className="text-sm font-semibold">Protect battery while plugged in</div>
                      <div className="text-xs text-muted">Stop charging at limit so always-on AC batteries last longer</div>
                    </div>
                    <div className="seg">
                      {([60, 80, 100] as const).map((pct) => (
                        <button
                          key={pct}
                          type="button"
                          aria-pressed={p.batteryChargeLimit === pct}
                          onClick={() => setPower({ batteryChargeLimit: pct })}
                        >
                          {pct}%
                        </button>
                      ))}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        </section>
      </div>

      <aside className="flex flex-col gap-4">
        <section className="card">
          <h2 className="font-display text-base font-bold">Freeze recovery & remote wake</h2>
          <div className="mt-2 divide-y divide-line-soft">
            <div className="flex items-center gap-3 py-3">
              <div className="flex-1">
                <div className="text-sm font-semibold">Hardware watchdog & panic reboot</div>
                <div className="text-xs text-muted">
                  {cap?.hasWatchdog
                    ? `Detected ${cap.watchdogDevice} · auto-reboots if the kernel freezes`
                    : "Configures systemd RuntimeWatchdogSec + kernel.panic=10"}
                </div>
              </div>
              <Switch
                checked={p.watchdogEnabled}
                onChange={(v) => setPower({ watchdogEnabled: v })}
                label="Watchdog"
              />
            </div>

            <div className="py-3">
              <div className="text-sm font-semibold">Wake-on-LAN (Ethernet)</div>
              <div className="mt-1 text-xs text-muted">
                {cap && cap.wolInterfaces.length > 0
                  ? "Persists WakeOnLan=magic in systemd-networkd .link files"
                  : "No Wake-on-LAN Ethernet adapters detected on this host"}
              </div>
              {cap && cap.wolInterfaces.length > 0 && (
                <div className="mt-2.5 flex flex-wrap gap-2">
                  {cap.wolInterfaces.map((w) => {
                    const active = p.wolInterfaces.includes(w.name);
                    return (
                      <button
                        key={w.name}
                        type="button"
                        onClick={() =>
                          setPower({
                            wolInterfaces: active
                              ? p.wolInterfaces.filter((x) => x !== w.name)
                              : [...p.wolInterfaces, w.name],
                          })
                        }
                        className={`chip h-8 px-3 ${active ? "bg-ink text-white" : "bg-slate-soft text-body"}`}
                      >
                        {w.name} {active ? "✓" : ""}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </section>

        <section className="card flex-1">
          <h2 className="font-display text-base font-bold">What we found</h2>
          <div className="mt-3 divide-y divide-line-soft text-[13px]">
            <div className="flex justify-between py-2">
              <span className="text-muted">Device class</span>
              <span className="font-semibold">{cap?.deviceLabel ?? "Detecting…"}</span>
            </div>
            <div className="flex justify-between py-2">
              <span className="text-muted">Model</span>
              <span className="font-semibold">
                {[cap?.vendor, cap?.productName].filter(Boolean).join(" ") || "Not exposed"}
              </span>
            </div>
            <div className="flex justify-between py-2">
              <span className="text-muted">Lid switch</span>
              <span className="font-semibold">{cap?.hasLidSwitch ? cap.lidState ?? "Present" : "Not present"}</span>
            </div>
            <div className="flex justify-between py-2">
              <span className="text-muted">Battery</span>
              <span className="font-semibold">
                {cap?.hasBattery ? `${cap.batteryPercent ?? "?"}% (${cap.batteryStatus ?? "detected"})` : "None"}
              </span>
            </div>
            <div className="flex justify-between py-2">
              <span className="text-muted">External UPS</span>
              <span className="font-semibold">{cap?.externalUps ?? "None connected"}</span>
            </div>
          </div>
        </section>
      </aside>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Step 5: System Disk (Install04Disk)
// ---------------------------------------------------------------------------

export function StepSystemDisk({
  disks,
  plan,
  onChangePlan,
}: {
  disks: DiskInventory | null;
  plan: InstallPlan;
  onChangePlan: (next: InstallPlan) => void;
}) {
  const [blinkMsg, setBlinkMsg] = useState<string | null>(null);
  const candidates = disks?.disks.filter((d) => d.role === "candidate") ?? [];
  const locked = disks?.disks.filter((d) => d.role !== "candidate") ?? [];
  const selected = candidates.find(
    (c) => (c.disk.byId ?? c.disk.path) === plan.systemDisk.byId,
  );

  async function blink(name: string) {
    setBlinkMsg(null);
    try {
      const res = await installerApi.blinkDisk(name);
      setBlinkMsg(res.message);
    } catch (e) {
      setBlinkMsg(e instanceof Error ? e.message : "Could not blink disk");
    }
  }

  return (
    <div className="grid grid-cols-1 items-stretch gap-5 xl:grid-cols-[1.5fr_1fr]">
      <section className="card flex flex-col gap-2.5 p-4" role="radiogroup" aria-label="System disk">
        <div className="flex items-center justify-between px-2 py-1">
          <h2 className="font-display text-base font-bold">Disks in this computer</h2>
          <span className="text-xs text-muted">{disks?.disks.length ?? 0} found</span>
        </div>

        {!disks?.available && (
          <div className="rounded-2xl border border-amber/30 bg-amber-soft p-4 text-xs text-amber-ink">
            {disks?.note ?? "Disk inventory unavailable on this platform."}
          </div>
        )}

        {candidates.map((c) => {
          const id = c.disk.byId ?? c.disk.path;
          const active = plan.systemDisk.byId === id;
          return (
            <div
              key={c.disk.name}
              role="radio"
              aria-checked={active}
              tabIndex={0}
              onClick={() =>
                onChangePlan({
                  ...plan,
                  systemDisk: {
                    ...plan.systemDisk,
                    byId: id,
                    serial: c.disk.serial ?? "",
                    expectedSizeBytes: c.disk.size,
                    model: c.disk.model,
                  },
                })
              }
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  onChangePlan({
                    ...plan,
                    systemDisk: {
                      ...plan.systemDisk,
                      byId: id,
                      serial: c.disk.serial ?? "",
                      expectedSizeBytes: c.disk.size,
                      model: c.disk.model,
                    },
                  });
                }
              }}
              className={`flex cursor-pointer items-start gap-3.5 rounded-2xl border p-4 transition-colors ${
                active ? "border-ink bg-subtle" : "border-line hover:border-ink/30"
              }`}
            >
              <span
                className={`mt-1 size-4 flex-none rounded-full border-2 ${
                  active ? "border-ink bg-ink shadow-[inset_0_0_0_3px_#fff]" : "border-line"
                }`}
              />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[15px] font-semibold">
                    {c.disk.model ?? c.disk.name} · {fmtGiB(c.disk.size)}
                  </span>
                  {c.recommended && <span className="chip bg-teal-soft text-teal">Recommended</span>}
                  {c.existingOs && <span className="chip bg-amber-soft text-amber-ink">Has {c.existingOs}</span>}
                </div>
                <div className="mt-1 truncate font-mono text-[11.5px] text-muted">
                  {id} · {c.disk.kind.toUpperCase()}
                  {c.disk.serial ? ` · serial ${c.disk.serial}` : ""}
                  {c.disk.smart?.health ? ` · SMART ${c.disk.smart.health}` : ""}
                </div>
                <div className="mt-1 text-xs text-muted">{c.reason}</div>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={(e) => {
                  e.stopPropagation();
                  void blink(c.disk.name);
                }}
              >
                Blink light
              </button>
            </div>
          );
        })}

        {blinkMsg && <div className="px-2 text-xs font-medium text-teal">{blinkMsg}</div>}

        {locked.length > 0 && (
          <>
            <div className="mt-2 px-2 text-[11px] font-semibold tracking-wider text-muted uppercase">
              Not offered
            </div>
            {locked.map((d) => (
              <div
                key={d.disk.name}
                className="flex items-start gap-3 rounded-2xl border border-line-soft bg-subtle/70 p-3.5 opacity-80"
              >
                <div className="min-w-0 flex-1">
                  <div className="text-sm font-semibold">
                    {d.disk.model ?? d.disk.name} · {fmtGiB(d.disk.size)}
                  </div>
                  <div className="mt-0.5 text-xs text-muted">{d.reason}</div>
                </div>
                <span className="chip bg-slate-soft text-body">
                  {d.role === "installer_media" ? "Installer" : d.role === "protected_data" ? "Protected" : "Too small"}
                </span>
              </div>
            ))}
          </>
        )}
      </section>

      <aside className="flex flex-col gap-4">
        <section className="card">
          <h2 className="font-display text-base font-bold">
            Plan for {selected?.disk.model ?? (plan.systemDisk.model || "system disk")}
          </h2>
          <div className="mt-3.5 flex h-7 overflow-hidden rounded-full text-[11px] font-semibold text-white">
            <span className="flex flex-1 items-center justify-center bg-[#646973]">ESP</span>
            <span className="flex flex-[2.2] items-center justify-center bg-teal">A</span>
            <span className="flex flex-[2.2] items-center justify-center bg-[#3FA79B]">B</span>
            <span className="flex flex-[1.5] items-center justify-center bg-amber">Rec</span>
            <span className="flex flex-[7] items-center justify-center bg-violet">State · apps</span>
          </div>
          <div className="mt-1.5 text-xs text-muted">Not to scale · updates install to the spare system slot</div>
          <dl className="mt-3 divide-y divide-line-soft text-[13px]">
            <div className="flex justify-between py-1.5">
              <dt className="text-muted">Boot (EFI)</dt>
              <dd className="font-semibold">512 MB</dd>
            </div>
            <div className="flex justify-between py-1.5">
              <dt className="text-muted">System A + B (EROFS)</dt>
              <dd className="font-semibold">2 × 4 GB</dd>
            </div>
            <div className="flex justify-between py-1.5">
              <dt className="text-muted">Feather Recovery</dt>
              <dd className="font-semibold">1.5 GB</dd>
            </div>
            <div className="flex justify-between py-1.5">
              <dt className="text-muted">State, apps & Docker</dt>
              <dd className="font-semibold">
                {plan.systemDisk.expectedSizeBytes > 10 * 1024 ** 3
                  ? `≈ ${fmtGiB(plan.systemDisk.expectedSizeBytes - 10 * 1024 ** 3)}`
                  : "Remaining space"}
              </dd>
            </div>
          </dl>
        </section>

        <section className="card border-rose/30 bg-rose-soft">
          <h2 className="font-display text-[15px] font-bold text-rose">Will be erased on this disk</h2>
          <p className="mt-2 text-xs leading-relaxed text-rose">
            {selected
              ? `All partitions on ${selected.disk.model ?? selected.disk.name} (${selected.disk.serial ?? "no serial"}).`
              : "Choose a candidate disk on the left to inspect its erase plan."}
          </p>
        </section>

        <section className="card border-green/30 bg-green-soft">
          <h2 className="font-display text-[15px] font-bold text-green-ink">Kept untouched</h2>
          <p className="mt-2 text-xs leading-relaxed text-green-ink">
            Every other drive, including ZFS data pools and the installer USB, is never opened for writing.
          </p>
        </section>
      </aside>
    </div>
  );
}

import { useCallback, useEffect, useState } from "react";
import { FeatherMark } from "../components/icons";
import { installerApi, openProgressSocket } from "./api";
import { InstallerShell, type A11yPrefs } from "./InstallerShell";
import {
  HeadlessPair,
  StepHardware,
  StepInstallType,
  StepPowerDevice,
  StepSystemDisk,
  StepWelcome,
} from "./steps/StepsA";
import {
  StepAccountSecurity,
  StepDataStorage,
  StepDone,
  StepFeatures,
  StepNetwork,
  StepProgress,
  StepReview,
} from "./steps/StepsB";
import type {
  DiskInventory,
  HardwareReport,
  InstallEvent,
  InstallPlan,
  InstallSnapshot,
  InstallerStatus,
  NetworkCheckReport,
  PlanValidation,
} from "./types";

export function InstallerApp() {
  const [status, setStatus] = useState<InstallerStatus | null>(null);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [step, setStep] = useState(1);
  const [a11y, setA11y] = useState<A11yPrefs>({ largeText: false, highContrast: false, screenReader: false });

  const [hw, setHw] = useState<HardwareReport | null>(null);
  const [disks, setDisks] = useState<DiskInventory | null>(null);
  const [netCheck, setNetCheck] = useState<NetworkCheckReport | null>(null);
  const [plan, setPlan] = useState<InstallPlan | null>(null);
  const [validation, setValidation] = useState<PlanValidation | null>(null);
  const [confirmLast4, setConfirmLast4] = useState("");
  const [execErr, setExecErr] = useState<string | null>(null);
  const [snap, setSnap] = useState<InstallSnapshot | null>(null);

  const loadAuthorizedData = useCallback(async () => {
    const [h, d, p, nc, prog] = await Promise.all([
      installerApi.hardware(),
      installerApi.disks(),
      installerApi.getPlan(),
      installerApi.networkCheck(),
      installerApi.progress(),
    ]);
    setHw(h);
    setDisks(d);
    setNetCheck(nc);
    if (prog.status !== "idle") setSnap(prog);

    // Pre-select recommended candidate disk if none selected yet.
    const nextPlan: InstallPlan = { ...p };
    if (!nextPlan.systemDisk.byId) {
      const rec = d.disks.find((c) => c.recommended) ?? d.disks.find((c) => c.role === "candidate");
      if (rec) {
        nextPlan.systemDisk = {
          ...nextPlan.systemDisk,
          byId: rec.disk.byId ?? rec.disk.path,
          serial: rec.disk.serial ?? "",
          expectedSizeBytes: rec.disk.size,
          model: rec.disk.model,
        };
      }
    }
    if (!nextPlan.network.interface && h.network[0]) {
      nextPlan.network = { ...nextPlan.network, interface: h.network[0].name };
    }
    setPlan(nextPlan);
    const val = await installerApi.validatePlan(nextPlan);
    setValidation(val);
  }, []);

  const init = useCallback(async () => {
    setLoadErr(null);
    try {
      const st = await installerApi.status();
      setStatus(st);
      if (!st.pairingRequired) {
        await loadAuthorizedData();
      }
    } catch (e) {
      setLoadErr(e instanceof Error ? e.message : "Could not reach Feather Installer backend");
    }
  }, [loadAuthorizedData]);

  useEffect(() => {
    void init();
  }, [init]);

  // Attach WebSocket whenever an installation is running.
  useEffect(() => {
    if (!snap || snap.status !== "running") return;
    const ws = openProgressSocket();
    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data as string) as InstallEvent;
        if (msg.type === "snapshot") {
          setSnap(msg.snapshot);
        } else if (msg.type === "log") {
          setSnap((prev) => (prev ? { ...prev, logs: [...prev.logs, msg.entry] } : prev));
        } else if (msg.type === "done") {
          void installerApi.progress().then(setSnap);
        }
      } catch {
        /* ignore malformed frame */
      }
    };
    return () => ws.close();
  }, [snap?.status]);

  const updatePlan = useCallback((next: InstallPlan) => {
    setPlan(next);
    void installerApi.savePlan(next).then(setValidation).catch(() => {});
  }, []);

  async function downloadSetupToml() {
    if (!plan) return;
    const text = await installerApi.exportSetupToml(plan);
    const blob = new Blob([text], { type: "application/toml" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "feather-setup.toml";
    a.click();
    URL.revokeObjectURL(url);
  }

  async function startInstall() {
    if (!plan) return;
    setExecErr(null);
    try {
      await installerApi.execute(plan, confirmLast4);
      const cur = await installerApi.progress();
      setSnap(cur);
    } catch (e) {
      setExecErr(e instanceof Error ? e.message : "Could not start installation");
    }
  }

  if (loadErr) {
    return (
      <main className="flex min-h-screen flex-col items-center justify-center gap-4 bg-ground px-4 text-center">
        <span className="flex size-16 items-center justify-center rounded-[22px] bg-ink">
          <FeatherMark size={34} />
        </span>
        <p className="text-sm text-muted">{loadErr}</p>
        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void init()}>
          Try again
        </button>
      </main>
    );
  }

  if (!status) {
    return (
      <main className="flex min-h-screen items-center justify-center bg-ground">
        <span className="live-dot" aria-label="Loading installer" />
      </main>
    );
  }

  if (status.pairingRequired) {
    return <HeadlessPair lanUrl={status.lanUrl} onPaired={() => void init()} />;
  }

  if (snap && snap.status === "succeeded") {
    return <StepDone snap={snap} />;
  }

  if (snap && (snap.status === "running" || snap.status === "failed" || snap.status === "cancelled")) {
    return (
      <StepProgress
        snap={snap}
        onCancel={() => void installerApi.cancel()}
        onBackToReview={() => setSnap(null)}
      />
    );
  }

  if (!plan) {
    return (
      <main className="flex min-h-screen items-center justify-center bg-ground">
        <span className="live-dot" aria-label="Loading plan" />
      </main>
    );
  }

  const meta: Record<number, { title: string; subtitle: string; titleRight?: React.ReactNode }> = {
    1: {
      title: "Welcome to Feather OS",
      subtitle:
        "Turn this computer into a private home server for your files, apps and backups. Nothing is changed until you approve the final plan.",
    },
    2: {
      title: "How would you like to install?",
      subtitle: "You can change any choice on the review screen before anything is written to disk.",
    },
    3: {
      title: hw && hw.blockingCount > 0 ? "Hardware attention needed" : "Your hardware is ready",
      subtitle: "Feather inspected real hardware on this machine.",
      titleRight: hw && (
        <div className="flex gap-2">
          <span className={`chip h-8 px-3 ${hw.blockingCount === 0 ? "bg-green-soft text-green-ink" : "bg-rose-soft text-rose"}`}>
            {hw.blockingCount} blocking
          </span>
          <span className="chip h-8 bg-amber-soft px-3 text-amber-ink">{hw.warningCount} warnings</span>
          <span className="chip h-8 bg-slate-soft px-3 text-body">{hw.optionalCount} optional</span>
        </div>
      ),
    },
    4: {
      title: "Keep it running like a server",
      subtitle:
        "Configure lid behaviour, sleep blocking, automatic power-on after a power cut, battery UPS and watchdog recovery.",
      titleRight: hw && (
        <div className="pill flex h-11 items-center gap-2.5 px-4 text-xs">
          <strong>{hw.power.deviceLabel}</strong>
          <span className="text-muted">
            {[hw.power.vendor, hw.power.productName].filter(Boolean).join(" ") || hw.osPlatform}
          </span>
        </div>
      ),
    },
    5: {
      title: "Where should Feather OS live?",
      subtitle: "The system disk holds Feather itself (A/B slots + Recovery + State). Data disks stay untouched.",
    },
    6: {
      title: "What will this server do?",
      subtitle: "Profiles only pre-select optional modules and suggest apps — everything can be changed later.",
    },
    7: {
      title: "Where will your files live?",
      subtitle: "Import an existing ZFS pool read-only, create a new pool from spare disks, or decide later.",
    },
    8: {
      title: "Name it and connect it",
      subtitle: "The defaults work for most homes. You can finish offline — updates and apps wait until you are online.",
    },
    9: {
      title: "Create your administrator",
      subtitle: "This account signs in to the web desktop and approves system changes. There is no default password.",
    },
    10: {
      title: "Check the plan before anything changes",
      subtitle: "Nothing has been written to any disk yet.",
      titleRight: (
        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void downloadSetupToml()}>
          Save as setup file
        </button>
      ),
    },
  };

  const canExecute =
    Boolean(validation?.valid) &&
    Boolean(validation?.serialLast4) &&
    confirmLast4.trim().toUpperCase() === validation?.serialLast4.toUpperCase();

  const currentMeta = meta[step] ?? meta[1]!;

  return (
    <InstallerShell
      version={status.version}
      step={step}
      title={currentMeta.title}
      subtitle={currentMeta.subtitle}
      titleRight={currentMeta.titleRight}
      remoteAvailable={Boolean(status.pairing)}
      a11y={a11y}
      onSelectStep={setStep}
      dock={
        <>
          {step > 1 && (
            <button
              type="button"
              className="btn btn-secondary btn-sm border-0"
              onClick={() => setStep((s) => Math.max(1, s - 1))}
            >
              Back
            </button>
          )}
          <span className="hidden px-2 text-xs text-muted sm:inline">
            {step === 10
              ? validation?.valid
                ? "Erases 1 system disk"
                : `${validation?.errors.length ?? 0} item(s) to fix`
              : `Step ${step} of 10`}
          </span>
          {step < 10 ? (
            <button type="button" className="btn btn-sm" onClick={() => setStep((s) => Math.min(10, s + 1))}>
              {step === 1 ? "Start setup →" : step === 9 ? "Review plan →" : "Continue →"}
            </button>
          ) : (
            <button
              type="button"
              className="btn btn-sm bg-rose hover:bg-rose/90"
              disabled={!canExecute}
              onClick={() => void startInstall()}
            >
              Erase and install
            </button>
          )}
        </>
      }
    >
      {step === 1 && (
        <StepWelcome
          status={status}
          plan={plan}
          a11y={a11y}
          onChangePlan={updatePlan}
          onChangeA11y={setA11y}
        />
      )}
      {step === 2 && (
        <StepInstallType
          status={status}
          disks={disks}
          plan={plan}
          onChangePlan={updatePlan}
          onImportedPlan={updatePlan}
        />
      )}
      {step === 3 && <StepHardware hw={hw} disks={disks} />}
      {step === 4 && <StepPowerDevice hw={hw} plan={plan} onChangePlan={updatePlan} />}
      {step === 5 && <StepSystemDisk disks={disks} plan={plan} onChangePlan={updatePlan} />}
      {step === 6 && <StepFeatures hw={hw} plan={plan} validation={validation} onChangePlan={updatePlan} />}
      {step === 7 && <StepDataStorage disks={disks} plan={plan} onChangePlan={updatePlan} />}
      {step === 8 && (
        <StepNetwork
          hw={hw}
          netCheck={netCheck}
          plan={plan}
          onChangePlan={updatePlan}
          onRecheck={() => void installerApi.networkCheck().then(setNetCheck)}
        />
      )}
      {step === 9 && <StepAccountSecurity hw={hw} plan={plan} onChangePlan={updatePlan} />}
      {step === 10 && (
        <StepReview
          plan={plan}
          validation={validation}
          confirmLast4={confirmLast4}
          onChangeConfirm={setConfirmLast4}
          onEditStep={setStep}
          error={execErr}
        />
      )}
    </InstallerShell>
  );
}

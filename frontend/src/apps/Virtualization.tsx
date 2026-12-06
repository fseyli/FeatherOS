import { useCallback, useEffect, useState, type FormEvent } from "react";
import { KpiCard } from "../components/widgets/StatCards";
import { Icon } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { ConfirmDialog, type ConfirmRequest, EmptyState, Modal, Notice } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { useAuth } from "../store/auth";

interface SysextModule {
  name: string;
  label: string;
  description: string;
  installed: boolean;
  merged: boolean;
}

interface GpuDevice {
  pciAddress: string;
  vendor: string;
  model: string;
  driver: string | null;
  iommuGroup: number | null;
  passthroughReady: boolean;
}

interface VmRecord {
  id: number;
  name: string;
  osLabel: string;
  vcpus: number;
  memoryMb: number;
  diskGb: number;
  diskPath: string;
  isoPath: string | null;
  firmware: string;
  gpuPci: string | null;
  state: string;
  createdAt: number;
}

interface ComputeOverview {
  host: {
    kvmAvailable: boolean;
    libvirtAvailable: boolean;
    incusAvailable: boolean;
    iommuEnabled: boolean;
    note: string | null;
    sysexts: SysextModule[];
    gpus: GpuDevice[];
  };
  vms: VmRecord[];
  allocation: {
    vcpusAllocated: number;
    vcpusTotal: number;
    memoryAllocatedMb: number;
    memoryTotalMb: number;
    diskAllocatedGb: number;
  };
}

export function Virtualization() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [tab, setTab] = useState<"vms" | "hardware">("vms");
  const [data, setData] = useState<ComputeOverview | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ tone: "ok" | "warn" | "error"; text: string } | null>(null);
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);

  // Create VM modal
  const [createOpen, setCreateOpen] = useState(false);
  const [name, setName] = useState("");
  const [osLabel, setOsLabel] = useState("Ubuntu 24.04 LTS");
  const [vcpus, setVcpus] = useState(2);
  const [memoryMb, setMemoryMb] = useState(4096);
  const [diskGb, setDiskGb] = useState(32);
  const [isoPath, setIsoPath] = useState("");
  const [firmware, setFirmware] = useState("uefi");
  const [gpuPci, setGpuPci] = useState("");
  const [busy, setBusy] = useState(false);
  const [formErr, setFormErr] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await api<ComputeOverview>("/compute/overview");
      setData(res);
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setFormErr(null);
    try {
      const res = await api<{ id: number; diskPath: string; warning?: string | null }>("/compute/vms", {
        method: "POST",
        body: {
          name: name.trim(),
          osLabel: osLabel.trim(),
          vcpus,
          memoryMb,
          diskGb,
          isoPath: isoPath.trim() || null,
          firmware,
          gpuPci: gpuPci.trim() || null,
        },
      });
      setCreateOpen(false);
      setName("");
      setIsoPath("");
      setGpuPci("");
      setBanner(
        res.warning
          ? { tone: "warn", text: `VM spec saved (${res.diskPath}), but hypervisor reported: ${res.warning}` }
          : { tone: "ok", text: `Virtual machine created at ${res.diskPath}.` },
      );
      await load();
    } catch (e2) {
      setFormErr(errorMessage(e2));
    } finally {
      setBusy(false);
    }
  };

  const vmAction = async (vmName: string, action: "start" | "shutdown" | "destroy" | "reboot") => {
    setBanner(null);
    try {
      await api(`/compute/vms/${encodeURIComponent(vmName)}/${action}`, { method: "POST" });
      setBanner({ tone: "ok", text: `Sent ${action} to ${vmName}.` });
      await load();
    } catch (e) {
      setBanner({ tone: "error", text: errorMessage(e) });
    }
  };

  const toggleSysext = async (mod: SysextModule) => {
    setBanner(null);
    try {
      await api(`/compute/sysext/${encodeURIComponent(mod.name)}`, {
        method: "POST",
        body: { enable: !mod.merged },
      });
      setBanner({ tone: "ok", text: `${mod.merged ? "Unmerged" : "Merged"} extension ${mod.name}.` });
      await load();
    } catch (e) {
      setBanner({ tone: "error", text: errorMessage(e) });
    }
  };

  const alloc = data?.allocation;
  const vcpuPct = alloc && alloc.vcpusTotal > 0 ? Math.min(100, (alloc.vcpusAllocated / alloc.vcpusTotal) * 100) : 0;
  const memPct = alloc && alloc.memoryTotalMb > 0 ? Math.min(100, (alloc.memoryAllocatedMb / alloc.memoryTotalMb) * 100) : 0;

  return (
    <div className="mt-7 flex flex-col gap-5">
      {/* Header matching Virtualization.html */}
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Virtualization</h1>
            <HelpButton topic="vms" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">
            {data
              ? `${data.vms.length} virtual machine${data.vms.length === 1 ? "" : "s"} · ${data.host.gpus.length} GPU${data.host.gpus.length === 1 ? "" : "s"} · KVM, libvirt & systemd-sysext`
              : "KVM / libvirt virtual machines and GPU manager"}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg" role="tablist" aria-label="Compute view">
            <button type="button" role="tab" aria-selected={tab === "vms"} onClick={() => setTab("vms")}>
              Virtual machines
            </button>
            <button type="button" role="tab" aria-selected={tab === "hardware"} onClick={() => setTab("hardware")}>
              GPUs &amp; Modules
            </button>
          </div>
          {isAdmin && (
            <button
              type="button"
              className="btn"
              onClick={() => {
                setFormErr(null);
                setCreateOpen(true);
              }}
            >
              <Icon name="plus" size={16} /> New VM
            </button>
          )}
        </div>
      </div>

      {data?.host.note && <Notice tone="info">{data.host.note}</Notice>}
      {banner && <Notice tone={banner.tone}>{banner.text}</Notice>}
      {error && <Notice tone="error">{error}</Notice>}

      {loading && !data ? (
        <div className="mt-12 flex justify-center">
          <span className="live-dot" />
        </div>
      ) : (
        data && (
          <>
            {/* Hypervisor status strip + allocation (v3 W8) */}
            <section className="mb-4 flex animate-enter flex-wrap items-center gap-1.5 rounded-[30px] bg-surface p-1.5 shadow-[var(--shadow-card)] sm:rounded-full">
              <span className="flex h-[44px] items-center gap-2 rounded-full bg-ink px-4 text-[14px] font-semibold text-white">
                <Icon name="cpu" size={16} /> Hypervisor
              </span>
              {(
                [
                  ["KVM", data.host.kvmAvailable],
                  ["libvirt", data.host.libvirtAvailable],
                  ["Incus", data.host.incusAvailable],
                ] as const
              ).map(([name, on]) => (
                <span key={name} className="flex h-[44px] items-center gap-2 px-3 text-[14px]">
                  <span className={`size-2 rounded-full ${on ? "bg-green" : "bg-[var(--line-strong)]"}`} />
                  <span className="font-semibold">{name}</span>
                  <span className="text-muted">{on ? "Ready" : "Off"}</span>
                </span>
              ))}
              {(!data.host.kvmAvailable || !data.host.iommuEnabled) && (
                <span className="flex h-[44px] items-center gap-2 rounded-full bg-[var(--warn-softer)] px-3.5 text-[14px]">
                  <Icon name="alertTriangle" size={16} className="text-amber" />
                  <span className="font-mono text-[13px]">{data.host.kvmAvailable ? "IOMMU off" : "/dev/kvm not found"}</span>
                  {data.host.kvmAvailable ? null : <span className="text-muted">· IOMMU {data.host.iommuEnabled ? "on" : "off"}</span>}
                </span>
              )}
            </section>
            <div className="mb-5 grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
              <KpiCard index={0} label="vCPU" icon="cpu" value={String(alloc?.vcpusAllocated ?? 0)} sub={`of ${alloc?.vcpusTotal ?? 0} · ${Math.round(vcpuPct)}%`} />
              <KpiCard index={1} label="Memory" icon="memory" value={`${((alloc?.memoryAllocatedMb ?? 0) / 1024).toFixed(1)} GB`} sub={`of ${((alloc?.memoryTotalMb ?? 0) / 1024).toFixed(0)} GB · ${Math.round(memPct)}%`} />
              <KpiCard index={2} label="Virtual disks" icon="storage" value={`${alloc?.diskAllocatedGb ?? 0} GB`} sub="Provisioned" />
              <KpiCard index={3} label="GPUs" icon="monitor" value={String(data.host.gpus.length)} sub={data.host.iommuEnabled ? "Passthrough ready" : "No passthrough"} />
            </div>

            {tab === "vms" && (
              <div className="grid grid-cols-1 gap-5 md:grid-cols-2 xl:grid-cols-4">
                {data.vms.map((vm) => {
                  const running = vm.state.toLowerCase().includes("run");
                  return (
                    <article key={vm.id} className="card flex flex-col gap-3.5 transition-transform duration-300 hover:-translate-y-0.5">
                      <div className="flex items-center gap-3">
                        <span className={`flex size-10 flex-none items-center justify-center rounded-xl ${running ? "bg-teal-soft text-teal" : "bg-slate-soft text-body"}`}>
                          <Icon name="monitor" size={18} />
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-sm font-bold text-ink">{vm.name}</div>
                          <div className="truncate text-xs text-muted">{vm.osLabel}</div>
                        </div>
                        <span className={`chip ${running ? "bg-green-soft text-green-ink" : "bg-slate-soft text-muted"}`}>
                          {running && <span className="live-dot" />}
                          {running ? "Running" : vm.state}
                        </span>
                      </div>

                      <div
                        className={`flex h-24 flex-col justify-center rounded-2xl p-3 font-mono text-[11px] ${
                          running ? "bg-[#1B1D22] text-[#9FD8CF]" : "bg-ground text-muted"
                        }`}
                      >
                        {running ? (
                          <>
                            <div>domain: {vm.name} ({vm.firmware.toUpperCase()})</div>
                            <div>disk: {vm.diskPath}</div>
                            <div>vnc: 127.0.0.1 (auto)</div>
                          </>
                        ) : (
                          <div className="text-center font-sans text-xs">Powered off · {vm.firmware.toUpperCase()}</div>
                        )}
                      </div>

                      <div className="flex flex-col gap-1.5 text-xs text-muted">
                        <div className="flex justify-between">
                          <span>vCPU</span>
                          <strong className="text-body">{vm.vcpus} cores</strong>
                        </div>
                        <div className="flex justify-between">
                          <span>Memory</span>
                          <strong className="text-body">{(vm.memoryMb / 1024).toFixed(1)} GB</strong>
                        </div>
                        <div className="flex justify-between">
                          <span>Disk</span>
                          <strong className="text-body">{vm.diskGb} GB qcow2</strong>
                        </div>
                        {vm.gpuPci && (
                          <div className="flex justify-between">
                            <span>GPU passthrough</span>
                            <strong className="font-mono text-teal">{vm.gpuPci}</strong>
                          </div>
                        )}
                      </div>

                      {isAdmin && (
                        <div className="mt-auto flex items-center justify-between gap-2 border-t border-line-soft pt-3">
                          <button
                            type="button"
                            className="icon-btn size-8! text-muted hover:text-rose"
                            aria-label={`Delete ${vm.name}`}
                            onClick={() =>
                              setConfirm({
                                title: `Remove virtual machine “${vm.name}”?`,
                                body: "Undefines the libvirt domain and removes it from Feather OS. Disk image files under /DATA/VMs are kept unless manually deleted.",
                                confirmLabel: "Remove VM",
                                danger: true,
                                run: async () => {
                                  await api(`/compute/vms/${encodeURIComponent(vm.name)}`, { method: "DELETE" });
                                  await load();
                                },
                              })
                            }
                          >
                            <Icon name="trash" size={15} />
                          </button>
                          <div className="flex gap-1.5">
                            {running ? (
                              <button type="button" className="btn btn-sm" onClick={() => void vmAction(vm.name, "shutdown")}>
                                Stop
                              </button>
                            ) : (
                              <button type="button" className="btn btn-sm bg-teal!" onClick={() => void vmAction(vm.name, "start")}>
                                Start
                              </button>
                            )}
                          </div>
                        </div>
                      )}
                    </article>
                  );
                })}

                {/* Dashed Create VM card matching Virtualization.html */}
                {isAdmin && (
                  <button
                    type="button"
                    onClick={() => {
                      setFormErr(null);
                      setCreateOpen(true);
                    }}
                    className="flex min-h-[280px] flex-col items-center justify-center gap-3 rounded-[22px] border-[1.5px] border-dashed border-line bg-transparent p-6 text-center transition-colors hover:border-teal hover:bg-surface/60"
                  >
                    <span className="flex size-12 items-center justify-center rounded-2xl border border-line bg-surface text-ink">
                      <Icon name="plus" size={22} />
                    </span>
                    <span className="text-sm font-semibold text-ink">Create virtual machine</span>
                    <span className="max-w-[200px] text-xs text-muted">From an ISO image, UEFI/BIOS template, or GPU passthrough</span>
                  </button>
                )}
              </div>
            )}

            {tab === "hardware" && (
              <div className="grid grid-cols-1 gap-5 lg:grid-cols-12">
                {/* GPU & IOMMU Manager */}
                <section className="card flex flex-col gap-4 lg:col-span-6">
                  <div className="flex items-center justify-between">
                    <div>
                      <h2 className="font-display text-base font-bold">GPU manager &amp; PCI passthrough</h2>
                      <p className="text-xs text-muted">Detected PCI graphics devices, kernel drivers, and IOMMU isolation groups</p>
                    </div>
                    <span className={`chip ${data.host.iommuEnabled ? "bg-green-soft text-green-ink" : "bg-slate-soft text-muted"}`}>
                      IOMMU {data.host.iommuEnabled ? "Enabled" : "Not detected"}
                    </span>
                  </div>
                  {data.host.gpus.length === 0 ? (
                    <EmptyState icon="cpu" title="No PCI GPUs reported">
                      GPU hardware probing (`lspci -Dnnk` &amp; `/sys/kernel/iommu_groups`) runs on Linux hosts.
                    </EmptyState>
                  ) : (
                    <div className="flex flex-col gap-2.5">
                      {data.host.gpus.map((g) => (
                        <div key={g.pciAddress} className="rounded-2xl border border-line-soft bg-subtle/60 p-3.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-sm font-semibold text-ink">{g.model}</span>
                            <span className={`chip ${g.passthroughReady ? "bg-teal-soft text-teal" : "bg-slate-soft text-body"}`}>
                              {g.passthroughReady ? "VFIO ready" : g.driver ?? "No driver"}
                            </span>
                          </div>
                          <div className="mt-1 font-mono text-xs text-muted">
                            PCI {g.pciAddress} · {g.vendor}
                            {g.iommuGroup != null ? ` · IOMMU group ${g.iommuGroup}` : ""}
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </section>

                {/* systemd-sysext Optional Modules */}
                <section className="card flex flex-col gap-4 lg:col-span-6">
                  <div>
                    <h2 className="font-display text-base font-bold">Optional OS modules (systemd-sysext)</h2>
                    <p className="text-xs text-muted">Keep the immutable base OS lean — merge extensions only when needed</p>
                  </div>
                  <div className="flex flex-col divide-y divide-line-soft">
                    {data.host.sysexts.map((mod) => (
                      <div key={mod.name} className="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-1 last:pb-1">
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-2">
                            <span className="text-sm font-semibold text-ink">{mod.label}</span>
                            <span className={`chip ${mod.merged ? "bg-green-soft text-green-ink" : "bg-slate-soft text-muted"}`}>
                              {mod.merged ? "Active" : mod.installed ? "Installed" : "Not installed"}
                            </span>
                          </div>
                          <p className="mt-0.5 text-xs text-muted">{mod.description}</p>
                        </div>
                        {isAdmin && (
                          <button type="button" className="btn btn-secondary btn-sm" onClick={() => void toggleSysext(mod)}>
                            {mod.merged ? "Unmerge" : "Merge"}
                          </button>
                        )}
                      </div>
                    ))}
                  </div>
                </section>
              </div>
            )}
          </>
        )
      )}

      {/* Create VM Modal */}
      <Modal
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        title="Create virtual machine"
        subtitle="Provisions a qcow2 disk in /DATA/VMs and defines a KVM/libvirt domain."
        footer={
          <>
            <button type="button" className="btn btn-secondary" onClick={() => setCreateOpen(false)}>
              Cancel
            </button>
            <button type="submit" form="create-vm-form" className="btn" disabled={busy}>
              {busy ? "Creating…" : "Create VM"}
            </button>
          </>
        }
      >
        <form id="create-vm-form" onSubmit={(e) => void handleCreate(e)} className="flex flex-col gap-3.5">
          <div className="grid grid-cols-2 gap-3">
            <label className="field">
              VM name
              <input value={name} onChange={(e) => setName(e.target.value)} placeholder="ubuntu-dev" required />
            </label>
            <label className="field">
              Guest OS label
              <input value={osLabel} onChange={(e) => setOsLabel(e.target.value)} placeholder="Ubuntu 24.04 LTS" required />
            </label>
          </div>
          <div className="grid grid-cols-3 gap-3">
            <label className="field">
              vCPUs
              <input type="number" min={1} max={64} value={vcpus} onChange={(e) => setVcpus(Number(e.target.value))} />
            </label>
            <label className="field">
              Memory (MiB)
              <input type="number" min={256} max={524288} step={256} value={memoryMb} onChange={(e) => setMemoryMb(Number(e.target.value))} />
            </label>
            <label className="field">
              Disk (GB)
              <input type="number" min={4} max={16384} value={diskGb} onChange={(e) => setDiskGb(Number(e.target.value))} />
            </label>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <label className="field">
              Firmware
              <select value={firmware} onChange={(e) => setFirmware(e.target.value)}>
                <option value="uefi">UEFI (OVMF)</option>
                <option value="bios">Legacy BIOS</option>
              </select>
            </label>
            <label className="field">
              PCI GPU passthrough (optional)
              <input value={gpuPci} onChange={(e) => setGpuPci(e.target.value)} placeholder="0000:01:00.0" spellCheck={false} />
            </label>
          </div>
          <label className="field">
            Installer ISO path (optional, e.g. /DATA/ISOs/ubuntu.iso)
            <input value={isoPath} onChange={(e) => setIsoPath(e.target.value)} placeholder="/DATA/ISOs/ubuntu-24.04.iso" spellCheck={false} />
          </label>
          {formErr && <Notice tone="error">{formErr}</Notice>}
        </form>
      </Modal>

      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </div>
  );
}

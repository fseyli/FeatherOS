import { useEffect, useState } from "react";
import { formatBytes, formatUptime, splitBytes, splitRate } from "../../lib/format";
import { AnimatedNumber } from "../../lib/motion";
import { href } from "../../lib/router";
import type { DiskStats, Snapshot } from "../../lib/types";
import { HISTORY_LENGTH, useTelemetry } from "../../store/telemetry";
import { Icon } from "../icons";
import { Skeleton } from "../ui";
import { Ring } from "./Ring";
import { Sparkline } from "./Sparkline";

function SystemSkeleton() {
  return (
    <section className="card" aria-hidden="true">
      <div className="flex items-center justify-between">
        <Skeleton className="h-4 w-16" />
        <Skeleton className="size-7 rounded-full" />
      </div>
      <div className="mt-4 grid grid-cols-2 gap-3">
        <div className="flex items-center gap-2.5">
          <Skeleton className="size-14 rounded-full" />
          <div className="flex flex-col gap-1.5">
            <Skeleton className="h-5 w-11" />
            <Skeleton className="h-3 w-8" />
          </div>
        </div>
        <div className="flex items-center gap-2.5">
          <Skeleton className="size-14 rounded-full" />
          <div className="flex flex-col gap-1.5">
            <Skeleton className="h-5 w-11" />
            <Skeleton className="h-3 w-8" />
          </div>
        </div>
      </div>
      <div className="mt-4 flex gap-2">
        <Skeleton className="h-6 flex-1 rounded-full" />
        <Skeleton className="h-6 flex-1 rounded-full" />
        <Skeleton className="h-6 flex-1 rounded-full" />
      </div>
    </section>
  );
}

function StorageSkeleton() {
  return (
    <section className="card" aria-hidden="true">
      <div className="flex items-center justify-between">
        <Skeleton className="h-4 w-16" />
        <Skeleton className="h-3.5 w-14" />
      </div>
      <Skeleton className="mt-3.5 h-6 w-36" />
      <Skeleton className="mt-3 h-2 w-full rounded-full" />
      <div className="mt-3.5 grid grid-cols-2 gap-2">
        <Skeleton className="h-3.5 w-20" />
        <Skeleton className="h-3.5 w-20" />
      </div>
    </section>
  );
}

function NetworkSkeleton() {
  return (
    <section className="card" aria-hidden="true">
      <div className="flex items-center justify-between">
        <Skeleton className="h-4 w-16" />
        <Skeleton className="h-3.5 w-24" />
      </div>
      <div className="mt-3.5 grid grid-cols-2 gap-2">
        <Skeleton className="h-9 w-24" />
        <Skeleton className="h-9 w-24" />
      </div>
      <Skeleton className="mt-3 h-10 w-full rounded-xl" />
    </section>
  );
}

function useClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(id);
  }, []);
  return now;
}

export function ClockWidget({ snapshot }: { snapshot: Snapshot | null }) {
  const now = useClock();
  const connection = useTelemetry((s) => s.connection);
  const live = connection === "live";
  const hours = String(now.getHours()).padStart(2, "0");
  const minutes = String(now.getMinutes()).padStart(2, "0");
  const blink = now.getSeconds() % 2 === 0;

  return (
    <section className="card animate-enter [animation-delay:.12s]">
      <div className="flex items-center justify-between gap-3">
        <span className="tabular font-display text-[38px] leading-none font-extrabold tracking-tight">
          {hours}
          <span className={`inline-block transition-opacity duration-500 ${blink ? "opacity-100" : "opacity-35"}`}>:</span>
          {minutes}
        </span>
        <span className={`chip ${live ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"}`}>
          {live ? <span className="live-dot" /> : null}
          {live ? "Live" : connection === "reconnecting" ? "Reconnecting" : "Connecting"}
        </span>
      </div>
      <div className="mt-2.5 flex items-center justify-between gap-3 text-[13px] text-muted">
        <span>{now.toLocaleDateString([], { weekday: "long", month: "short", day: "numeric" })}</span>
        {snapshot && <span className="tabular">Up {formatUptime(snapshot.host.uptimeSecs)}</span>}
      </div>
    </section>
  );
}

export function SystemWidget({ snapshot }: { snapshot: Snapshot | null }) {
  if (!snapshot) return <SystemSkeleton />;
  const { cpu, memory } = snapshot;
  const memoryPercent = memory.total ? (memory.used / memory.total) * 100 : 0;
  return (
    <section className="card card-interactive group animate-enter [animation-delay:.18s]">
      <div className="flex items-center justify-between">
        <h2 className="font-display text-[15px] font-bold">System</h2>
        <a href={href("monitor")} aria-label="Open monitor" className="icon-btn size-[30px]! bg-ground">
          <Icon name="arrowUpRight" size={14} className="ic-arrow-nudge" />
        </a>
      </div>
      <div className="mt-3.5 grid grid-cols-2 gap-2">
        <div className="flex items-center gap-2.5">
          <Ring value={cpu.usage} color="var(--color-teal)" label={`CPU ${Math.round(cpu.usage)}%`} />
          <div>
            <div className="font-display text-lg font-extrabold">
              <AnimatedNumber value={cpu.usage} format={(n) => `${Math.round(n)}%`} />
            </div>
            <div className="text-xs text-muted">CPU</div>
          </div>
        </div>
        <div className="flex items-center gap-2.5">
          <Ring value={memoryPercent} color="var(--color-blue)" label={`Memory ${Math.round(memoryPercent)}%`} />
          <div>
            <div className="font-display text-lg font-extrabold">
              <AnimatedNumber value={memoryPercent} format={(n) => `${Math.round(n)}%`} />
            </div>
            <div className="text-xs text-muted">RAM</div>
          </div>
        </div>
      </div>
      <div className="mt-3.5 flex flex-wrap gap-2">
        <span className="chip flex-1 justify-center bg-slate-soft text-body">
          {cpu.temperature != null ? `${Math.round(cpu.temperature)}°C` : `${snapshot.host.logicalCores} cores`}
        </span>
        <span className="chip flex-1 justify-center bg-slate-soft text-body">Load {snapshot.load[0].toFixed(2)}</span>
        <span className="chip flex-1 justify-center bg-slate-soft text-body">
          {splitBytes(memory.used)[0]} / {formatBytes(memory.total, 0)}
        </span>
      </div>
    </section>
  );
}

const DISK_COLORS = ["var(--color-violet)", "var(--color-blue)", "var(--color-teal)", "var(--color-amber)"];

/** Real data disks first: skip boot partitions when larger volumes exist. */
export function dataDisks(disks: DiskStats[]): DiskStats[] {
  const filtered = disks.filter((d) => !d.mountPoint.startsWith("/boot"));
  return (filtered.length ? filtered : disks).slice().sort((a, b) => b.total - a.total);
}

export function StorageWidget({ snapshot }: { snapshot: Snapshot | null }) {
  if (!snapshot) return <StorageSkeleton />;
  const disks = dataDisks(snapshot.disks).slice(0, 4);
  const total = disks.reduce((sum, d) => sum + d.total, 0);
  const used = disks.reduce((sum, d) => sum + (d.total - d.available), 0);
  const [usedValue, usedUnit] = splitBytes(used, 2);

  return (
    <section className="card card-interactive group animate-enter [animation-delay:.24s]">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <h2 className="font-display text-[15px] font-bold">Storage</h2>
          <span className="text-xs text-muted">
            · {disks.length} vol{disks.length === 1 ? "" : "s"}
          </span>
        </div>
        <a href={href("storage")} aria-label="Open storage" className="icon-btn size-[30px]! bg-ground">
          <Icon name="arrowUpRight" size={14} className="ic-arrow-nudge" />
        </a>
      </div>
      <div className="tabular mt-3 flex items-baseline gap-1.5">
        <span className="font-display text-[22px] font-extrabold">
          {usedValue} {usedUnit}
        </span>
        <span className="text-[13px] text-muted">of {formatBytes(total)}</span>
      </div>
      <div className="mt-2.5 flex h-2 gap-0.5 overflow-hidden rounded-full bg-slate-soft">
        {disks.map((disk, i) => (
          <span
            key={disk.mountPoint}
            className="h-full origin-left transition-[width] duration-700 ease-(--ease-feather)"
            style={{ width: `${total ? ((disk.total - disk.available) / total) * 100 : 0}%`, background: DISK_COLORS[i % 4] }}
          />
        ))}
      </div>
      <ul className="mt-3 grid grid-cols-2 gap-x-2.5 gap-y-1.5 text-xs text-muted">
        {disks.map((disk, i) => (
          <li key={disk.mountPoint} className="flex min-w-0 items-center gap-1.5" title={`${disk.name} · ${disk.fileSystem}`}>
            <span className="size-2 flex-none rounded-[3px]" style={{ background: DISK_COLORS[i % 4] }} />
            <span className="truncate">{disk.mountPoint}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function NetworkWidget({ snapshot }: { snapshot: Snapshot | null }) {
  const history = useTelemetry((s) => s.history);
  if (!snapshot) return <NetworkSkeleton />;
  const { network } = snapshot;
  const [rxValue, rxUnit] = splitRate(network.rxBps);
  const [txValue, txUnit] = splitRate(network.txBps);
  const primary = network.interfaces.find((i) => i.name === network.primary);
  const address = primary?.addresses.find((a) => a.includes(".")) ?? primary?.addresses[0];

  return (
    <section className="card card-interactive group animate-enter [animation-delay:.3s]">
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <h2 className="font-display text-[15px] font-bold">Network</h2>
          <span className="tabular truncate text-xs text-muted">{[network.primary, address].filter(Boolean).join(" · ")}</span>
        </div>
        <a href={href("network")} aria-label="Open network" className="icon-btn size-[30px]! shrink-0 bg-ground">
          <Icon name="arrowUpRight" size={14} className="ic-arrow-nudge" />
        </a>
      </div>
      <div className="mt-3 grid grid-cols-2 gap-2">
        <div>
          <div className="flex items-center gap-1 text-xs text-muted">
            <Icon name="arrowDown" size={12} className="text-teal" />
            Download
          </div>
          <div className="tabular mt-0.5 font-display text-[17px] font-extrabold">
            {rxValue} <span className="text-xs text-muted">{rxUnit}</span>
          </div>
        </div>
        <div>
          <div className="flex items-center gap-1 text-xs text-muted">
            <Icon name="arrowUp" size={12} className="text-blue" />
            Upload
          </div>
          <div className="tabular mt-0.5 font-display text-[17px] font-extrabold">
            {txValue} <span className="text-xs text-muted">{txUnit}</span>
          </div>
        </div>
      </div>
      <Sparkline
        className="mt-2.5 block"
        height={42}
        capacity={HISTORY_LENGTH}
        label="Network throughput, last few minutes"
        series={[
          { values: history.rx, color: "var(--color-teal)", fill: true },
          { values: history.tx, color: "var(--color-blue)" },
        ]}
      />
    </section>
  );
}

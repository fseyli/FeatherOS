import type { ReactNode } from "react";
import { splitBytes, splitRate } from "../../lib/format";
import { AnimatedFigure, AnimatedNumber } from "../../lib/motion";
import { href, type Route } from "../../lib/router";
import type { Snapshot } from "../../lib/types";
import { useTelemetry } from "../../store/telemetry";
import { Icon } from "../icons";
import { dataDisks } from "./SystemWidgets";

/** W1 §4.4 — black stat card shell: label row, big number, chip, mini visual. */
export function StatCard({
  label,
  meta,
  to,
  index = 0,
  children,
}: {
  label: ReactNode;
  meta?: ReactNode;
  to?: Route;
  index?: number;
  children: ReactNode;
}) {
  return (
    <section className="stat animate-enter" style={{ animationDelay: `${0.08 + index * 0.055}s` }}>
      <div className="flex items-center justify-between gap-3">
        <span className="stat-label min-w-0 truncate">{label}</span>
        <span className="flex flex-none items-center gap-3">
          {meta != null && <span className="stat-label tabular text-on-panel-muted">{meta}</span>}
          {to && (
            <a href={href(to)} className="stat-go" aria-label="Open details">
              <Icon name="arrowUpRight" size={14} className="ic-arrow-nudge" />
            </a>
          )}
        </span>
      </div>
      <div className="flex min-h-[64px] items-end justify-between gap-3">{children}</div>
    </section>
  );
}

function StatSkeleton({ index }: { index: number }) {
  return (
    <section className="stat animate-enter" style={{ animationDelay: `${0.08 + index * 0.055}s` }} aria-hidden="true">
      <span className="h-4 w-24 rounded-full bg-panel-2" />
      <span className="mt-6 h-8 w-20 rounded-lg bg-panel-2" />
      <span className="h-6 w-16 rounded-full bg-panel-2" />
    </section>
  );
}

/** Thin vertical bars, newest on the right (the CPU "barcode"). */
function Barcode({ values, count = 24 }: { values: number[]; count?: number }) {
  const recent = values.slice(-count);
  const padded = [...Array(Math.max(0, count - recent.length)).fill(0), ...recent];
  return (
    <svg width={count * 5} height={44} viewBox={`0 0 ${count * 5} 44`} aria-hidden="true" className="flex-none">
      {padded.map((v, i) => {
        const h = Math.max(3, Math.min(44, (v / 100) * 44 * 2.2 + 3));
        return (
          <rect
            key={i}
            x={i * 5}
            y={44 - h}
            width={3}
            height={h}
            rx={1}
            fill={i === count - 1 ? "#fff" : "rgba(255,255,255,.38)"}
            style={{ transition: "height var(--d-slow) var(--ease-out), y var(--d-slow) var(--ease-out)" }}
          />
        );
      })}
    </svg>
  );
}

function linePath(values: number[], width: number, height: number, max?: number): string {
  if (values.length < 2) return "";
  const top = max ?? Math.max(...values, 1);
  const step = width / (Math.max(values.length, 30) - 1);
  const start = width - (values.length - 1) * step;
  return values
    .map((v, i) => `${i ? "L" : "M"}${(start + i * step).toFixed(1)} ${(height - 3 - (v / top) * (height - 8)).toFixed(1)}`)
    .join(" ");
}

/** Area sparkline in white with an end dot. */
function MiniSpark({ values, max, width = 120 }: { values: number[]; max?: number; width?: number }) {
  const height = 44;
  const d = linePath(values, width, height, max);
  const last = values.length > 1 ? d.split(" ").slice(-2) : null;
  return (
    <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} aria-hidden="true" className="flex-none overflow-visible">
      {d && (
        <>
          <path d={`${d} L${width} ${height} L${width - (values.length - 1) * (width / (Math.max(values.length, 30) - 1))} ${height} Z`} fill="rgba(255,255,255,.08)" className="chart-line chart-fade" />
          <path d={d} fill="none" stroke="#fff" strokeWidth={1.8} strokeLinejoin="round" strokeLinecap="round" className="chart-line chart-draw" />
          {last && <circle cx={Number(last[0]!.replace(/[ML]/, ""))} cy={Number(last[1])} r={3.2} fill="var(--ink)" stroke="#fff" strokeWidth={1.8} />}
        </>
      )}
    </svg>
  );
}

export function CpuStat({ snapshot, index }: { snapshot: Snapshot | null; index: number }) {
  const cpuHistory = useTelemetry((s) => s.history.cpu);
  if (!snapshot) return <StatSkeleton index={index} />;
  const { cpu, host, load } = snapshot;
  return (
    <StatCard
      index={index}
      to="monitor"
      label={`CPU · ${host.logicalCores} threads`}
      meta={cpu.temperature != null ? `${Math.round(cpu.temperature)}°C` : undefined}
    >
      <div className="flex flex-col items-start gap-2.5">
        <div className="stat-num">
          <AnimatedNumber value={cpu.usage} format={(n) => `${Math.round(n)}`} />
          <span className="stat-unit">%</span>
        </div>
        <span className="stat-chip">Load {load[0].toFixed(2)}</span>
      </div>
      <Barcode values={cpuHistory} />
    </StatCard>
  );
}

export function MemoryStat({ snapshot, index }: { snapshot: Snapshot | null; index: number }) {
  const memHistory = useTelemetry((s) => s.history.memory);
  if (!snapshot) return <StatSkeleton index={index} />;
  const { memory } = snapshot;
  const pct = memory.total ? (memory.used / memory.total) * 100 : 0;
  const [used, unit] = splitBytes(memory.used);
  const [total, totalUnit] = splitBytes(memory.total, 0);
  return (
    <StatCard index={index} to="monitor" label="Memory" meta={`${total} ${totalUnit}`}>
      <div className="flex flex-col items-start gap-2.5">
        <div className="stat-num">
          <AnimatedFigure text={used} />
          <span className="stat-unit">{unit}</span>
        </div>
        <span className="stat-chip">
          <AnimatedNumber value={pct} />% used
        </span>
      </div>
      <MiniSpark values={memHistory} max={100} width={110} />
    </StatCard>
  );
}

export function StorageStat({ snapshot, physicalDisks, index }: { snapshot: Snapshot | null; physicalDisks: number | null; index: number }) {
  if (!snapshot) return <StatSkeleton index={index} />;
  const volumes = dataDisks(snapshot.disks);
  const total = volumes.reduce((sum, d) => sum + d.total, 0);
  const used = volumes.reduce((sum, d) => sum + (d.total - d.available), 0);
  const free = volumes.reduce((sum, d) => sum + d.available, 0);
  const [usedValue, usedUnit] = splitBytes(used, 0);
  const [totalValue, totalUnit] = splitBytes(total, 1);
  const pct = total ? Math.round((used / total) * 100) : 0;
  const blocks = physicalDisks ?? 0;
  return (
    <StatCard
      index={index}
      to="storage"
      label={`Storage · ${volumes.length} volume${volumes.length === 1 ? "" : "s"}`}
      meta={`${totalValue} ${totalUnit}`}
    >
      <div className="flex min-w-0 flex-col items-start gap-2.5">
        <div className="stat-num">
          <AnimatedFigure text={usedValue} />
          <span className="stat-unit">{usedUnit}</span>
        </div>
        <span className="stat-chip">
          {pct}% used · {splitBytes(free, 1).join(" ")} free
        </span>
      </div>
      {blocks > 0 && (
        <div className="flex flex-none flex-col items-end gap-1.5">
          <span className="text-[11px] font-semibold tracking-[0.05em] text-on-panel-muted uppercase">Disks {blocks}</span>
          <div className="flex gap-1.5">
            {Array.from({ length: Math.min(blocks, 6) }, (_, i) => (
              <span key={i} className={`h-[34px] w-[22px] rounded-lg ${i === 0 ? "bg-white" : "bg-[#d9d8d3]"}`} />
            ))}
          </div>
        </div>
      )}
    </StatCard>
  );
}

export function NetworkStat({ snapshot, index }: { snapshot: Snapshot | null; index: number }) {
  const rx = useTelemetry((s) => s.history.rx);
  const tx = useTelemetry((s) => s.history.tx);
  if (!snapshot) return <StatSkeleton index={index} />;
  const { network } = snapshot;
  const primary = network.interfaces.find((i) => i.name === network.primary);
  const address = primary?.addresses.find((a) => a.includes(".")) ?? primary?.addresses[0];
  const [rxValue, rxUnit] = splitRate(network.rxBps);
  const [txValue, txUnit] = splitRate(network.txBps);
  const max = Math.max(...rx, ...tx, 1);
  const width = 104;
  return (
    <StatCard
      index={index}
      to="network"
      label={<span className="font-mono text-[13px]">{[network.primary, address].filter(Boolean).join(" · ") || "Network"}</span>}
    >
      <div className="flex flex-none gap-5">
        <div>
          <div className="flex items-center gap-1 text-[12.5px] text-on-panel-muted">
            <Icon name="arrowDown" size={12} /> Down
          </div>
          <div className="stat-num mt-1 text-[28px]!">
            <AnimatedFigure text={rxValue} />
            <span className="stat-unit text-[13px]!">{rxUnit}</span>
          </div>
        </div>
        <div>
          <div className="flex items-center gap-1 text-[12.5px] text-on-panel-muted">
            <Icon name="arrowUp" size={12} /> Up
          </div>
          <div className="stat-num mt-1 text-[28px]!">
            <AnimatedFigure text={txValue} />
            <span className="stat-unit text-[13px]!">{txUnit}</span>
          </div>
        </div>
      </div>
      <svg height={44} viewBox={`0 0 ${width} 44`} preserveAspectRatio="none" aria-hidden="true" className="hidden min-w-0 flex-1 sm:block" style={{ maxWidth: width }}>
        <path d={linePath(rx, width, 44, max)} fill="none" stroke="#fff" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" className="chart-line chart-draw" />
        <path d={linePath(tx, width, 44, max)} fill="none" stroke="rgba(255,255,255,.45)" strokeWidth={1.5} strokeDasharray="3 3" strokeLinecap="round" className="chart-line chart-fade" />
      </svg>
    </StatCard>
  );
}

/** Black KPI card used in page stat rows (Containers, Storage, VMs…). */
export function KpiCard({
  label,
  value,
  sub,
  icon,
  index = 0,
  to,
}: {
  label: ReactNode;
  value: string;
  sub?: ReactNode;
  icon?: import("../icons").IconName;
  index?: number;
  to?: Route;
}) {
  const m = /^([\d.,]+)\s*([A-Za-z%°/]+)$/.exec(value.trim());
  return (
    <section className="stat animate-enter justify-between" style={{ animationDelay: `${0.08 + index * 0.055}s` }}>
      <div className="flex items-center justify-between gap-3">
        <span className="stat-label min-w-0 truncate">{label}</span>
        {to ? (
          <a href={href(to)} className="stat-go" aria-label="Open details">
            <Icon name="arrowUpRight" size={14} className="ic-arrow-nudge" />
          </a>
        ) : (
          icon && (
            <span className="stat-go pointer-events-none">
              <Icon name={icon} size={15} />
            </span>
          )
        )}
      </div>
      <div className="flex flex-col items-start gap-2.5">
        <div className="stat-num">
          {m ? (
            <>
              <AnimatedFigure text={m[1]!} />
              <span className="stat-unit">{m[2]}</span>
            </>
          ) : (
            <AnimatedFigure text={value} />
          )}
        </div>
        {sub != null && <span className="stat-chip">{sub}</span>}
      </div>
    </section>
  );
}

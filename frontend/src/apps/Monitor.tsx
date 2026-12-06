import { useEffect, useState } from "react";
import { VolumeForecasts } from "./ServerReports";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { Sparkline } from "../components/widgets/Sparkline";
import { dataDisks } from "../components/widgets/SystemWidgets";
import { api } from "../lib/api";
import { formatBytes, formatPercent, formatRate, formatUptime } from "../lib/format";
import type { Snapshot } from "../lib/types";
import { HISTORY_LENGTH, useTelemetry } from "../store/telemetry";
import { DoctorPanel, type DoctorReport, EventsAlertsPanel } from "./monitor/DoctorAlertsPanels";

type MonitorTab = "metrics" | "doctor" | "alerts";
type RangeKey = "live" | "1h" | "24h" | "7d" | "30d";

interface HistoryPoint {
  ts: number;
  cpuPct: number;
  memPct: number;
  tempC: number | null;
  rxBps: number;
  txBps: number;
  powerWatts: number | null;
}

interface PowerSensorReport {
  watts: number | null;
  measured: boolean;
  source: string;
  detail: string;
  raplDomains: { name: string; watts: number }[];
  ups: {
    name: string;
    model: string | null;
    status: string;
    onBattery: boolean;
    lowBattery: boolean;
    chargePercent: number | null;
    runtimeSecs: number | null;
    loadPercent: number | null;
    realPowerWatts: number | null;
  } | null;
}

interface PulseHistoryResponse {
  range: string;
  count: number;
  peakCpu: number;
  peakMem: number;
  points: HistoryPoint[];
  power: PowerSensorReport | null;
}

function Kpi({
  label,
  icon,
  tone,
  value,
  detail,
  badge,
  series,
  color,
  max,
  delay,
}: {
  label: string;
  icon: IconName;
  tone: string;
  value: string;
  detail: string;
  badge?: string;
  series?: number[];
  color: string;
  max?: number;
  delay: number;
}) {
  return (
    <section className="stat col-span-12 animate-enter sm:col-span-6 xl:col-span-3" style={{ animationDelay: `${delay}s` }} data-tone={tone}>
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="stat-label truncate">{label}</span>
          {badge && <span className="stat-chip h-[22px]! text-[11px]!">{badge}</span>}
        </div>
        <span className="stat-go pointer-events-none">
          <Icon name={icon} size={15} />
        </span>
      </div>
      <div className="flex items-end justify-between gap-3">
        <span className="stat-num">{value}</span>
        {series && series.length > 0 && (
          <div className="w-[120px] opacity-90" style={{ color }}>
            <Sparkline height={36} width={120} max={max} capacity={Math.max(series.length, 10)} series={[{ values: series, color: "#ffffff" }]} />
          </div>
        )}
      </div>
      <div className="truncate text-[12.5px] text-on-panel-muted" title={detail}>
        {detail}
      </div>
    </section>
  );
}

const RANGES = [
  { id: "live", label: "Live" },
  { id: "1h", label: "1H" },
  { id: "24h", label: "24H" },
  { id: "7d", label: "7D" },
  { id: "30d", label: "30D" },
] as const;

const RANGE_TITLE: Record<RangeKey, string> = {
  live: `last ${Math.round((HISTORY_LENGTH * 1.5) / 60)} minutes`,
  "1h": "last hour",
  "24h": "last 24 hours",
  "7d": "last 7 days",
  "30d": "last 30 days",
};

function Legend({ color, label, dashed }: { color: string; label: string; dashed?: boolean }) {
  return (
    <span className="flex items-center gap-1.5 text-xs text-body">
      <i className="inline-block h-0 w-3.5 border-t-2" style={{ borderColor: color, borderStyle: dashed ? "dashed" : "solid" }} />
      {label}
    </span>
  );
}

function Loading() {
  return (
    <div className="mt-7 flex flex-col gap-5" role="status" aria-label="Waiting for the first telemetry sample">
      <div className="skeleton h-12 w-56" />
      <div className="skeleton h-4 w-96 max-w-full" />
      <div className="grid grid-cols-2 gap-5 xl:grid-cols-4">
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="skeleton h-[150px] rounded-[28px]" />
        ))}
      </div>
      <div className="grid gap-5 lg:grid-cols-3">
        <div className="skeleton h-[340px] rounded-[28px] lg:col-span-2" />
        <div className="skeleton h-[340px] rounded-[28px]" />
      </div>
    </div>
  );
}

export function Monitor() {
  const snapshot = useTelemetry((s) => s.snapshot);
  const history = useTelemetry((s) => s.history);
  if (!snapshot) return <Loading />;
  return <MonitorView snapshot={snapshot} history={history} />;
}

function MonitorView({ snapshot, history }: { snapshot: Snapshot; history: ReturnType<typeof useTelemetry.getState>["history"] }) {
  const [tab, setTab] = useState<MonitorTab>("metrics");
  const [range, setRange] = useState<RangeKey>("live");
  const [dbHistory, setDbHistory] = useState<PulseHistoryResponse | null>(null);
  const [power, setPower] = useState<PowerSensorReport | null>(null);
  const [doctorAlertCount, setDoctorAlertCount] = useState<number>(0);
  const [unreadEvents, setUnreadEvents] = useState<number>(0);

  useEffect(() => {
    void api<PowerSensorReport>("/pulse/power")
      .then(setPower)
      .catch(() => {});
    void api<{ report: DoctorReport }>("/doctor/report")
      .then((r) => setDoctorAlertCount(r.report.criticalCount + r.report.warningCount))
      .catch(() => {});
    void api<{ unread: number }>("/pulse/events")
      .then((r) => setUnreadEvents(r.unread))
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (range === "live") {
      setDbHistory(null);
      return;
    }
    let active = true;
    void api<PulseHistoryResponse>(`/pulse/history?range=${range}`)
      .then((res) => {
        if (!active) return;
        setDbHistory(res);
        if (res.power) setPower(res.power);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [range]);

  const { cpu, memory, network, host } = snapshot;
  const memoryPercent = memory.total ? (memory.used / memory.total) * 100 : 0;

  const cpuSeries = range === "live" ? history.cpu : (dbHistory?.points.map((p) => p.cpuPct) ?? []);
  const memSeries = range === "live" ? history.memory : (dbHistory?.points.map((p) => p.memPct) ?? []);
  const rxSeries = range === "live" ? history.rx : (dbHistory?.points.map((p) => p.rxBps) ?? []);
  const txSeries = range === "live" ? history.tx : (dbHistory?.points.map((p) => p.txBps) ?? []);
  const chartCapacity = range === "live" ? HISTORY_LENGTH : Math.max(cpuSeries.length, 2);

  const peakCpu = range === "live" ? (history.cpu.length ? Math.max(...history.cpu) : cpu.usage) : (dbHistory?.peakCpu ?? cpu.usage);
  const disks = dataDisks(snapshot.disks);
  const interfaces = network.interfaces.filter((i) => !i.virtual || i.rxTotal + i.txTotal > 0);

  const powerValue = power?.measured && power.watts != null ? `${power.watts.toFixed(1)} W` : snapshot.load[0].toFixed(2);
  const powerLabel = power?.measured ? "Power" : "Load average";
  const powerBadge = power?.measured ? "Measured" : undefined;
  const powerDetail = power?.measured
    ? power.detail
    : `5m ${snapshot.load[1].toFixed(2)} · 15m ${snapshot.load[2].toFixed(2)} · no power sensor`;

  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Monitor</h1>
            <HelpButton topic="monitor" showDirectory />
            <span className="chip bg-green-soft text-green-ink">
              <span className="live-dot" />
              Live
            </span>
          </div>
          <p className="mt-1 text-sm text-muted">
            {host.cpuModel || host.arch} · {host.logicalCores} threads · {formatBytes(memory.total, 0)} RAM · up{" "}
            {formatUptime(host.uptimeSecs)}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <div className="seg" role="tablist" aria-label="Monitor views">
            <button type="button" role="tab" aria-selected={tab === "metrics"} onClick={() => setTab("metrics")}>
              Metrics &amp; Power
            </button>
            <button type="button" role="tab" aria-selected={tab === "doctor"} onClick={() => setTab("doctor")} className="inline-flex items-center gap-1.5">
              Doctor
              {doctorAlertCount > 0 && <span className="rounded-full bg-amber-soft px-1.5 py-0.5 text-[11px] font-bold text-amber-ink">{doctorAlertCount}</span>}
            </button>
            <button type="button" role="tab" aria-selected={tab === "alerts"} onClick={() => setTab("alerts")} className="inline-flex items-center gap-1.5">
              Events &amp; Alerts
              {unreadEvents > 0 && <span className="rounded-full bg-rose-soft px-1.5 py-0.5 text-[11px] font-bold text-rose">{unreadEvents}</span>}
            </button>
          </div>
          <a href={`/api/pulse/export?range=${range === "live" ? "24h" : range}`} className="btn btn-secondary">
            <Icon name="download" size={16} />
            Export CSV
          </a>
        </div>
      </section>

      {tab === "doctor" && (
        <DoctorPanel onReportUpdate={(r) => setDoctorAlertCount(r.criticalCount + r.warningCount)} />
      )}

      {tab === "alerts" && <EventsAlertsPanel onUnreadChange={setUnreadEvents} />}

      {tab === "metrics" && (
        <>
          <div className="grid grid-cols-12 gap-5">
            <Kpi
              label="CPU"
              icon="cpu"
              tone="bg-teal-soft text-teal"
              value={formatPercent(cpu.usage)}
              detail={`Peak ${formatPercent(peakCpu)} · ${cpu.frequencyMhz ? `${(cpu.frequencyMhz / 1000).toFixed(2)} GHz` : `${host.logicalCores} threads`}`}
              series={cpuSeries}
              max={100}
              color="var(--color-teal)"
              delay={0.12}
            />
            <Kpi
              label="Memory"
              icon="memory"
              tone="bg-blue-soft text-blue"
              value={formatPercent(memoryPercent)}
              detail={`${formatBytes(memory.used)} of ${formatBytes(memory.total)}`}
              series={memSeries}
              max={100}
              color="var(--color-blue)"
              delay={0.16}
            />
            <Kpi
              label="Temperature"
              icon="temperature"
              tone="bg-amber-soft text-amber-ink"
              value={cpu.temperature != null ? `${Math.round(cpu.temperature)}°C` : "—"}
              detail={cpu.temperature != null ? "CPU package" : "No CPU sensor reported"}
              color="var(--color-amber)"
              delay={0.2}
            />
            <Kpi
              label={powerLabel}
              icon="power"
              tone="bg-violet-soft text-violet"
              value={powerValue}
              badge={powerBadge}
              detail={powerDetail}
              color="var(--color-violet)"
              delay={0.24}
            />

            <section className="card col-span-12 flex animate-enter flex-col [animation-delay:.22s] lg:col-span-8">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div>
                  <h2 className="font-display text-base font-bold">CPU and memory · {RANGE_TITLE[range]}</h2>
                  <div className="mt-1 flex gap-3.5">
                    <Legend color="var(--color-ink)" label="CPU" />
                    <Legend color="var(--color-muted)" label="Memory" dashed />
                  </div>
                </div>
                <div className="seg" role="group" aria-label="Time range">
                  {RANGES.map((r) => (
                    <button key={r.id} type="button" aria-pressed={range === r.id} onClick={() => setRange(r.id)}>
                      {r.label}
                    </button>
                  ))}
                </div>
              </div>
              <div className="relative mt-5 flex-1">
                <div className="pointer-events-none absolute inset-0 flex flex-col justify-between" aria-hidden="true">
                  {[100, 75, 50, 25, 0].map((v) => (
                    <div key={v} className="flex items-center gap-2">
                      <span className="w-9 text-right text-[11px] tabular-nums text-muted">{v}%</span>
                      <span className="h-px flex-1 border-t border-line-soft" />
                    </div>
                  ))}
                </div>
                <div className="pl-11">
                  {cpuSeries.length > 0 ? (
                    <Sparkline
                      height={230}
                      width={760}
                      max={100}
                      capacity={chartCapacity}
                      strokeWidth={2.25}
                      label="CPU and memory usage"
                      series={[
                        { values: cpuSeries, color: "var(--color-ink)", fill: true },
                        { values: memSeries, color: "var(--color-muted)", dashed: true },
                      ]}
                    />
                  ) : (
                    <div className="flex h-[230px] items-center justify-center text-sm text-muted">
                      No stored samples in this window yet — samples are recorded every minute.
                    </div>
                  )}
                </div>
              </div>
              <p className="mt-3 text-xs text-muted">
                {range === "live"
                  ? `Live stream · peak ${formatPercent(peakCpu)}`
                  : `${dbHistory?.count ?? 0} stored sample${dbHistory?.count === 1 ? "" : "s"} · peak ${formatPercent(peakCpu)}`}
              </p>
            </section>

            <section className="col-span-12 flex animate-enter flex-col gap-5 rounded-[28px] bg-panel p-5 text-white [animation-delay:.26s] lg:col-span-4">
              <div className="flex items-center justify-between">
                <h2 className="font-display text-base font-bold">CPU threads</h2>
                <span className="text-xs text-white/55">{cpu.perCore.length} logical</span>
              </div>
              <div className={`grid gap-2 ${cpu.perCore.length <= 4 ? "grid-cols-4" : cpu.perCore.length <= 8 ? "grid-cols-8" : "grid-cols-8"}`}>
                {cpu.perCore.map((usage, index) => (
                  <div key={index} className="flex min-w-0 flex-col items-center gap-1.5">
                    <div className={`flex w-full items-end overflow-hidden rounded-xl bg-white/[0.08] ${cpu.perCore.length <= 8 ? "h-28" : "h-14"}`}>
                      <div
                        className="w-full rounded-xl bg-white transition-[height] duration-700 ease-(--ease-feather)"
                        style={{ height: `${Math.max(6, usage)}%` }}
                      />
                    </div>
                    {cpu.perCore.length <= 8 && <span className="text-xs font-semibold tabular-nums">{Math.round(usage)}%</span>}
                    <span className="font-mono text-[10px] text-white/50">#{index}</span>
                  </div>
                ))}
              </div>
              <dl className="mt-auto flex flex-col gap-2.5 border-t border-dashed border-white/15 pt-4 text-[13px]">
                <div className="flex justify-between">
                  <dt className="text-white/60">In use</dt>
                  <dd className="font-semibold tabular-nums">{formatBytes(memory.used)}</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-white/60">Cache &amp; buffers</dt>
                  <dd className="font-semibold tabular-nums">{formatBytes(Math.max(0, memory.total - memory.used - memory.available))}</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-white/60">Available</dt>
                  <dd className="font-semibold tabular-nums">{formatBytes(memory.available)}</dd>
                </div>
                <div className="flex justify-between">
                  <dt className="text-white/60">Swap</dt>
                  <dd className="font-semibold tabular-nums">
                    {memory.swapTotal ? `${formatBytes(memory.swapUsed)} of ${formatBytes(memory.swapTotal)}` : "Off"}
                  </dd>
                </div>
              </dl>
            </section>

            <section className="card col-span-12 flex animate-enter flex-col gap-3 [animation-delay:.27s] md:col-span-6 xl:col-span-4">
              <div className="flex items-center justify-between gap-2">
                <h2 className="font-display text-base font-bold">Power &amp; UPS</h2>
                <span className={`chip ${power?.measured ? "bg-green-soft text-green-ink" : "bg-subtle text-muted"}`}>
                  {power?.measured ? `Measured · ${power.source.toUpperCase()}` : "No sensor"}
                </span>
              </div>
              <div className={`flex items-start gap-3 rounded-2xl p-3.5 ${power?.measured ? "bg-subtle" : "hatch border border-dashed border-line"}`}>
                <span className={`flex size-10 flex-none items-center justify-center rounded-xl ${power?.measured ? "bg-sand text-sand-ink" : "bg-surface text-muted"}`}>
                  <Icon name="zap" size={18} />
                </span>
                <div className="min-w-0">
                  <div className="text-sm font-semibold text-ink">
                    {power?.measured && power.watts != null ? `Package draw · ${power.watts.toFixed(1)} W` : "Power draw unavailable"}
                  </div>
                  <p className="text-xs text-muted">{power?.detail ?? "Checking hardware sensors…"}</p>
                  {power && power.raplDomains.length > 0 && (
                    <div className="mt-2 flex flex-wrap gap-1.5">
                      {power.raplDomains.map((d) => (
                        <span key={d.name} className="chip bg-surface font-mono text-body">
                          {d.name} · {d.watts.toFixed(1)} W
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              </div>
              <div className={`flex items-start gap-3 rounded-2xl p-3.5 ${power?.ups ? "bg-subtle" : "hatch border border-dashed border-line"}`}>
                <span className="flex size-10 flex-none items-center justify-center rounded-xl bg-surface text-muted">
                  <Icon name="power" size={18} />
                </span>
                <div className="min-w-0">
                  {power?.ups ? (
                    <>
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-semibold text-ink">{power.ups.model ?? power.ups.name}</span>
                        <span className={`chip ${power.ups.onBattery ? "bg-amber-soft text-amber-ink" : "bg-green-soft text-green-ink"}`}>{power.ups.status}</span>
                      </div>
                      <div className="mt-1 flex flex-wrap gap-3 text-xs text-body">
                        {power.ups.chargePercent != null && <span>Battery <strong>{Math.round(power.ups.chargePercent)}%</strong></span>}
                        {power.ups.runtimeSecs != null && <span>Runtime <strong>{Math.round(power.ups.runtimeSecs / 60)} min</strong></span>}
                        {power.ups.loadPercent != null && <span>Load <strong>{Math.round(power.ups.loadPercent)}%</strong></span>}
                      </div>
                    </>
                  ) : (
                    <>
                      <div className="text-sm font-semibold text-ink">No UPS detected</div>
                      <p className="text-xs text-muted">Connect a USB UPS with Network UPS Tools for safe battery shutdown.</p>
                    </>
                  )}
                </div>
              </div>
            </section>

            <section className="card col-span-12 flex animate-enter flex-col [animation-delay:.29s] md:col-span-6 xl:col-span-4">
              <h2 className="font-display text-base font-bold">Sensors</h2>
              {snapshot.temperatures.length > 0 ? (
                <ul className="mt-2">
                  {snapshot.temperatures.slice(0, 6).map((t) => (
                    <li key={t.label} className="flex items-center justify-between gap-3 border-t border-line-soft py-3 text-sm first:border-t-0">
                      <span className="truncate text-body">{t.label}</span>
                      <span className={`font-semibold tabular-nums ${t.celsius >= 70 ? "text-rose" : "text-ink"}`}>{Math.round(t.celsius)}°C</span>
                    </li>
                  ))}
                </ul>
              ) : (
                <div className="hatch mt-3 flex flex-1 items-center justify-center rounded-2xl border border-dashed border-line p-5 text-center text-sm text-muted">
                  No temperature sensors reported on this machine
                </div>
              )}
            </section>

            <VolumeForecasts compact />

            <section className="card col-span-12 animate-enter [animation-delay:.3s]">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <h2 className="font-display text-base font-bold">Network</h2>
                <div className="flex gap-3.5">
                  <Legend color="var(--color-ink)" label={`↓ ${formatRate(network.rxBps)}`} />
                  <Legend color="var(--color-muted)" label={`↑ ${formatRate(network.txBps)}`} dashed />
                </div>
              </div>
              <Sparkline
                className="mt-4 block"
                height={130}
                width={1200}
                capacity={chartCapacity}
                strokeWidth={2.25}
                label="Network throughput"
                series={[
                  { values: rxSeries, color: "var(--color-ink)", fill: true },
                  { values: txSeries, color: "var(--color-muted)", dashed: true },
                ]}
              />
            </section>

            <section className="card col-span-12 animate-enter [animation-delay:.32s] lg:col-span-7">
              <h2 className="font-display text-base font-bold">Volumes</h2>
              <div className="mt-2 overflow-x-auto">
                <table className="w-full min-w-[560px] text-[13px]">
                  <thead>
                    <tr className="text-left text-xs text-muted">
                      <th className="py-2.5 pr-3 font-medium">Mount</th>
                      <th className="py-2.5 pr-3 font-medium">Device</th>
                      <th className="py-2.5 pr-3 font-medium">Type</th>
                      <th className="py-2.5 pr-3 font-medium">Size</th>
                      <th className="w-[34%] py-2.5 font-medium">Used</th>
                    </tr>
                  </thead>
                  <tbody>
                    {disks.map((disk) => {
                      const used = disk.total - disk.available;
                      const percent = disk.total ? (used / disk.total) * 100 : 0;
                      const tone = percent > 90 ? "bg-rose" : percent > 75 ? "bg-amber" : "bg-violet";
                      return (
                        <tr key={disk.mountPoint} className="border-t border-line-soft text-body">
                          <td className="py-3 pr-3 font-semibold text-ink">{disk.mountPoint}</td>
                          <td className="py-3 pr-3">{disk.name}</td>
                          <td className="py-3 pr-3">
                            <span className="chip bg-slate-soft text-body">
                              {disk.fileSystem}
                              {disk.kind !== "unknown" ? ` · ${disk.kind.toUpperCase()}` : ""}
                            </span>
                          </td>
                          <td className="py-3 pr-3">{formatBytes(disk.total)}</td>
                          <td className="py-3">
                            <div className="flex items-center gap-2">
                              <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-slate-soft">
                                <div className={`h-full rounded-full ${tone}`} style={{ width: `${percent}%` }} />
                              </div>
                              <span className="w-10 text-right">{formatPercent(percent)}</span>
                            </div>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </section>

            <section className="card col-span-12 animate-enter [animation-delay:.34s] lg:col-span-5">
              <h2 className="font-display text-base font-bold">Interfaces</h2>
              <ul className="mt-2">
                {interfaces.map((iface) => (
                  <li key={iface.name} className="flex items-center gap-3 border-t border-line-soft py-3 first:border-t-0">
                    <span
                      className={`flex size-9 flex-none items-center justify-center rounded-xl ${
                        iface.virtual ? "bg-slate-soft text-body" : "bg-teal-soft text-teal"
                      }`}
                    >
                      <Icon name="network" size={18} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 text-sm font-semibold">
                        {iface.name}
                        {iface.name === network.primary && <span className="chip bg-green-soft text-green-ink">Primary</span>}
                        {iface.virtual && <span className="chip bg-slate-soft text-body">Virtual</span>}
                      </div>
                      <div className="truncate text-xs text-muted">
                        {iface.addresses.length ? iface.addresses.join(", ") : "No address"}
                      </div>
                    </div>
                    <div className="text-right text-xs text-body">
                      <div>↓ {formatRate(iface.rxBps)}</div>
                      <div>↑ {formatRate(iface.txBps)}</div>
                    </div>
                  </li>
                ))}
              </ul>
            </section>
          </div>
        </>
      )}
    </>
  );
}

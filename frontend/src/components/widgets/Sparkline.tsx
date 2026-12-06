import { useId, useState } from "react";

interface Series {
  values: number[];
  color: string;
  dashed?: boolean;
  fill?: boolean;
}

interface SparklineProps {
  series: Series[];
  width?: number;
  height?: number;
  /** Fixed upper bound (e.g. 100 for percentages); otherwise scales to the data. */
  max?: number;
  /** Number of samples the x-axis spans, so a short history fills from the right. */
  capacity?: number;
  className?: string;
  label?: string;
  strokeWidth?: number;
}

interface Pt {
  x: number;
  y: number;
}

function toPoints(values: number[], width: number, height: number, max: number, capacity: number): Pt[] {
  if (values.length === 0) return [];
  const step = width / Math.max(capacity - 1, 1);
  const start = width - step * (values.length - 1);
  const pad = 3;
  return values.map((v, i) => ({
    x: start + i * step,
    y: height - pad - (Math.max(0, v) / max) * (height - pad * 2),
  }));
}

/** Monotone cubic Bezier path so live telemetry curves stay smooth without overshooting zero. */
function buildSmoothPath(pts: Pt[]): string {
  if (pts.length === 0) return "";
  if (pts.length === 1) return `M${pts[0]!.x.toFixed(1)} ${pts[0]!.y.toFixed(1)}`;
  const d: string[] = [`M${pts[0]!.x.toFixed(1)} ${pts[0]!.y.toFixed(1)}`];
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)]!;
    const p1 = pts[i]!;
    const p2 = pts[i + 1]!;
    const p3 = pts[Math.min(pts.length - 1, i + 2)]!;

    const dx = p2.x - p1.x;
    const t1 = (p2.y - p0.y) / 6;
    const t2 = (p3.y - p1.y) / 6;
    const minY = Math.min(p1.y, p2.y);
    const maxY = Math.max(p1.y, p2.y);
    const c1y = Math.min(maxY, Math.max(minY, p1.y + t1));
    const c2y = Math.min(maxY, Math.max(minY, p2.y - t2));
    d.push(
      `C${(p1.x + dx / 3).toFixed(1)} ${c1y.toFixed(1)}, ${(p2.x - dx / 3).toFixed(1)} ${c2y.toFixed(1)}, ${p2.x.toFixed(1)} ${p2.y.toFixed(1)}`,
    );
  }
  return d.join(" ");
}

function formatHoverVal(v: number, max?: number): string {
  if (max === 100) return `${v.toFixed(1)}%`;
  if (v >= 1024 * 1024) return `${(v / (1024 * 1024)).toFixed(1)} MB/s`;
  if (v >= 1024) return `${(v / 1024).toFixed(1)} KB/s`;
  return `${v.toFixed(0)} B/s`;
}

/** Smooth SVG telemetry sparkline with gradient fill, live endpoint dot, and hover crosshair. */
export function Sparkline({
  series,
  width = 240,
  height = 44,
  max,
  capacity,
  className = "",
  label,
  strokeWidth = 2,
}: SparklineProps) {
  const gradientId = useId();
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const longest = Math.max(1, ...series.map((s) => s.values.length));
  const span = Math.max(capacity ?? longest, 2);
  const top = max ?? Math.max(1, ...series.flatMap((s) => s.values)) * 1.15;
  const interactive = longest >= 2;
  const step = width / Math.max(span - 1, 1);
  const primaryValues = series[0]?.values ?? [];
  const startX = width - step * Math.max(primaryValues.length - 1, 0);

  const hoverX = hoverIdx != null ? startX + hoverIdx * step : null;
  const primaryPts = toPoints(primaryValues, width, height, top, span);
  const lastPt = primaryPts[primaryPts.length - 1];
  const primaryColor = series[0]?.color ?? "var(--color-teal)";

  return (
    <div className={`relative select-none ${className}`}>
      <svg
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        width="100%"
        height={height}
        role={label ? "img" : undefined}
        aria-label={label}
        aria-hidden={label ? undefined : true}
        onMouseMove={
          interactive
            ? (e) => {
                const rect = e.currentTarget.getBoundingClientRect();
                const relX = ((e.clientX - rect.left) / Math.max(rect.width, 1)) * width;
                const idx = Math.round((relX - startX) / step);
                if (idx >= 0 && idx < primaryValues.length) setHoverIdx(idx);
                else setHoverIdx(null);
              }
            : undefined
        }
        onMouseLeave={interactive ? () => setHoverIdx(null) : undefined}
      >
        {/* Subtle horizontal baseline grid */}
        <line
          x1={0}
          y1={height * 0.5}
          x2={width}
          y2={height * 0.5}
          stroke="var(--color-line)"
          strokeOpacity={0.75}
          strokeDasharray="2 4"
          vectorEffect="non-scaling-stroke"
        />

        {series.map((s, index) => {
          const pts = toPoints(s.values, width, height, top, span);
          const line = buildSmoothPath(pts);
          if (!line || pts.length === 0) return null;
          const firstX = pts[0]!.x.toFixed(1);
          const lastX = pts[pts.length - 1]!.x.toFixed(1);
          const showFill = s.fill ?? (index === 0 && !s.dashed);
          return (
            <g key={index}>
              {showFill && (
                <>
                  <defs>
                    <linearGradient id={`${gradientId}-${index}`} x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor={s.color} stopOpacity="0.16" />
                      <stop offset="100%" stopColor={s.color} stopOpacity="0" />
                    </linearGradient>
                  </defs>
                  <path
                    d={`${line} L${lastX} ${height} L${firstX} ${height} Z`}
                    fill={`url(#${gradientId}-${index})`}
                  />
                </>
              )}
              <path
                d={line}
                fill="none"
                stroke={s.color}
                strokeWidth={strokeWidth}
                strokeLinejoin="round"
                strokeLinecap="round"
                strokeDasharray={s.dashed ? "5 5" : undefined}
                vectorEffect="non-scaling-stroke"
              />
            </g>
          );
        })}

        {interactive && hoverX != null && (
          <line
            x1={hoverX}
            y1={0}
            x2={hoverX}
            y2={height}
            stroke="#16181D"
            strokeOpacity={0.22}
            strokeDasharray="3 4"
            vectorEffect="non-scaling-stroke"
          />
        )}
      </svg>

      {/* Unstretched live endpoint dot on the newest sample */}
      {lastPt && hoverIdx == null && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full ring-2 ring-surface"
          style={{
            left: `${(lastPt.x / width) * 100}%`,
            top: `${(lastPt.y / height) * 100}%`,
            background: primaryColor,
          }}
        />
      )}

      {interactive && hoverIdx != null && hoverX != null && (
        <div
          className="pointer-events-none absolute -top-1 z-10 rounded-xl bg-ink px-2.5 py-1 text-[11px] font-semibold text-white shadow-md"
          style={{ left: `${Math.min(72, Math.max(2, (hoverX / width) * 100))}%` }}
        >
          <div className="tabular flex items-center gap-2.5">
            {series.map((s, idx) => {
              const v = s.values[hoverIdx];
              if (v == null) return null;
              return (
                <span key={idx} className="inline-flex items-center gap-1 whitespace-nowrap">
                  <i className="inline-block size-2 rounded-full" style={{ background: s.color }} />
                  {formatHoverVal(v, max)}
                </span>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}

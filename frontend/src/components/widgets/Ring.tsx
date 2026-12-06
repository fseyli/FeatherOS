import { useEffect, useId, useState, type ReactNode } from "react";
import { clamp } from "../../lib/format";

interface RingProps {
  value: number;
  size?: number;
  stroke?: number;
  color: string;
  label: string;
  children?: ReactNode;
}

/** Circular gauge that sweeps from 12 o'clock to its value with a subtle tonal gradient sheen. */
export function Ring({ value, size = 56, stroke = 7, color, label, children }: RingProps) {
  const gradId = useId();
  const radius = (size - stroke) / 2;
  const circumference = 2 * Math.PI * radius;
  const [mounted, setMounted] = useState(false);
  useEffect(() => {
    const id = requestAnimationFrame(() => setMounted(true));
    return () => cancelAnimationFrame(id);
  }, []);
  const pct = clamp(mounted ? value : 0);
  const offset = circumference * (1 - pct / 100);

  return (
    <div className="relative flex-none" style={{ width: size, height: size }}>
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} role="img" aria-label={label}>
        <defs>
          <linearGradient id={gradId} x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor={color} stopOpacity="0.82" />
            <stop offset="100%" stopColor={color} stopOpacity="1" />
          </linearGradient>
        </defs>
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke="var(--color-slate-soft)"
          strokeWidth={stroke}
        />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={radius}
          fill="none"
          stroke={`url(#${gradId})`}
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={circumference}
          strokeDashoffset={offset}
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
          style={{ transition: "stroke-dashoffset 1.1s var(--ease-feather)" }}
        />
      </svg>
      {children && <div className="tabular absolute inset-0 flex flex-col items-center justify-center">{children}</div>}
    </div>
  );
}

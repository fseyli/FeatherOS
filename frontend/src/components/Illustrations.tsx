import { LINE_ICONS, type LineIconName } from "../lib/lineIcons";

/**
 * Empty-state spot illustrations in the v3 line style: 1.6px strokes, round
 * caps, theme colours only (so they work in dark mode), one tinted accent.
 */
export type IllustrationKind =
  | "caughtUp"
  | "emptyFolder"
  | "noResults"
  | "noBackups"
  | "noApps"
  | "noSnapshots"
  | "noDevices"
  | "noMedia"
  | "noActivity"
  | "offline";

const S = { stroke: "var(--line-strong)", strokeWidth: 1.6, strokeLinecap: "round", strokeLinejoin: "round", fill: "none" } as const;
const A = { stroke: "var(--good-ink)", strokeWidth: 1.8, strokeLinecap: "round", strokeLinejoin: "round", fill: "none" } as const;

function Frame({ children, className }: { children: React.ReactNode; className: string }) {
  return (
    <svg width="96" height="72" viewBox="0 0 96 72" className={`spot ${className}`} aria-hidden="true">
      {children}
    </svg>
  );
}

/** A line icon placed inside the 96x72 frame at (x, y), drawn at `s` px. */
function Glyph({ name, x, y, s = 24, accent = true }: { name: LineIconName; x: number; y: number; s?: number; accent?: boolean }) {
  const k = s / 24;
  return (
    <g transform={`translate(${x} ${y}) scale(${k})`}>
      <path d={LINE_ICONS[name]} {...(accent ? A : S)} strokeWidth={(accent ? 1.8 : 1.6) / k} />
    </g>
  );
}

export function SpotIllustration({ kind, className = "" }: { kind: IllustrationKind; className?: string }) {
  switch (kind) {
    case "caughtUp":
      return (
        <Frame className={className}>
          <rect x="18" y="14" width="60" height="44" rx="14" {...S} fill="var(--surface)" />
          <circle cx="48" cy="36" r="13" fill="var(--sage)" />
          <path d="M42.5 36.3 46.2 40 53.5 32.6" {...A} className="spot-draw" />
          <circle cx="27" cy="23" r="1.6" fill="var(--line-strong)" />
          <circle cx="70" cy="50" r="1.6" fill="var(--line-strong)" />
        </Frame>
      );
    case "emptyFolder":
      return (
        <Frame className={className}>
          <path d="M16 22a5 5 0 0 1 5-5h14l5 5h35a5 5 0 0 1 5 5v24a5 5 0 0 1-5 5H21a5 5 0 0 1-5-5z" {...S} fill="var(--surface)" />
          <path d="M16 29h64" {...S} />
          <rect x="34" y="37" width="28" height="4" rx="2" fill="var(--sage)" />
          <rect x="40" y="45" width="16" height="3" rx="1.5" fill="var(--surface-3)" />
        </Frame>
      );
    case "noResults":
      return (
        <Frame className={className}>
          <circle cx="44" cy="32" r="16" {...A} fill="var(--sage)" fillOpacity="0.6" />
          <path d="m56 44 10 10" {...A} strokeWidth="2.4" />
          <path d="M38 32h12" {...A} />
          <circle cx="22" cy="20" r="1.6" fill="var(--line-strong)" />
          <circle cx="74" cy="22" r="1.6" fill="var(--line-strong)" />
        </Frame>
      );
    case "noBackups":
      return (
        <Frame className={className}>
          <rect x="20" y="12" width="56" height="48" rx="14" {...S} fill="var(--surface)" />
          <path d="M48 20 36 24.6v7.2c0 6.2 4.8 11 12 13.4 7.2-2.4 12-7.2 12-13.4v-7.2z" {...A} fill="var(--sage)" />
          <path d="m43.5 32.6 3 3 6-6.2" {...A} className="spot-draw" />
        </Frame>
      );
    case "noApps":
      return (
        <Frame className={className}>
          <rect x="22" y="12" width="22" height="22" rx="7" {...S} fill="var(--surface)" />
          <rect x="52" y="12" width="22" height="22" rx="7" {...S} fill="var(--surface)" />
          <rect x="22" y="40" width="22" height="22" rx="7" {...S} fill="var(--surface)" />
          <rect x="52" y="40" width="22" height="22" rx="7" fill="var(--sage)" stroke="var(--good-ink)" strokeWidth="1.6" strokeDasharray="3 3" />
          <path d="M63 46v10M58 51h10" {...A} />
        </Frame>
      );
    case "noSnapshots":
      return (
        <Frame className={className}>
          <rect x="18" y="20" width="60" height="38" rx="12" {...S} fill="var(--surface)" />
          <path d="M36 20l4-6h16l4 6" {...S} />
          <circle cx="48" cy="39" r="10" {...A} fill="var(--sage)" />
          <path d="M48 34v5l3 2" {...A} />
        </Frame>
      );
    case "noDevices":
      return (
        <Frame className={className}>
          <path d="M20 54a28 28 0 0 1 56 0" {...S} strokeDasharray="2 5" />
          <path d="M30 54a18 18 0 0 1 36 0" {...S} strokeDasharray="2 5" />
          <circle cx="48" cy="52" r="7" {...A} fill="var(--sage)" />
          <Glyph name="phone" x={14} y={16} s={18} accent={false} />
          <Glyph name="pc" x={64} y={14} s={20} accent={false} />
        </Frame>
      );
    case "noMedia":
      return (
        <Frame className={className}>
          <rect x="30" y="10" width="44" height="34" rx="10" {...S} fill="var(--surface-2)" transform="rotate(8 52 27)" />
          <rect x="22" y="22" width="48" height="38" rx="11" {...S} fill="var(--surface)" />
          <path d="M22 50l12-11 9 8 7-6 20 15" {...S} />
          <circle cx="56" cy="33" r="4" {...A} fill="var(--sage)" />
        </Frame>
      );
    case "noActivity":
      return (
        <Frame className={className}>
          <rect x="16" y="14" width="64" height="44" rx="14" {...S} fill="var(--surface)" />
          <path d="M24 38h10l4-9 6 17 5-11 4 3h19" {...A} className="spot-draw" />
        </Frame>
      );
    case "offline":
      return (
        <Frame className={className}>
          <rect x="22" y="14" width="52" height="18" rx="6" {...S} fill="var(--surface)" />
          <rect x="22" y="38" width="52" height="18" rx="6" {...S} fill="var(--surface)" />
          <circle cx="31" cy="23" r="1.6" fill="var(--line-strong)" />
          <circle cx="31" cy="47" r="1.6" fill="var(--line-strong)" />
          <circle cx="70" cy="56" r="9" fill="var(--bad-soft)" stroke="var(--bad)" strokeWidth="1.6" />
          <path d="M67 53l6 6M73 53l-6 6" stroke="var(--bad)" strokeWidth="1.8" strokeLinecap="round" />
        </Frame>
      );
  }
}

/** Generic spot for any line icon: the icon on a tinted tile inside a soft dashed frame. */
export function IconSpot({ name, className = "" }: { name: LineIconName; className?: string }) {
  return (
    <Frame className={className}>
      <rect x="20" y="10" width="56" height="52" rx="16" {...S} fill="none" strokeDasharray="3 5" />
      <rect x="32" y="20" width="32" height="32" rx="10" fill="var(--sage)" />
      <Glyph name={name} x={38} y={26} s={20} />
      <circle cx="16" cy="36" r="1.6" fill="var(--line-strong)" />
      <circle cx="80" cy="24" r="1.6" fill="var(--line-strong)" />
    </Frame>
  );
}

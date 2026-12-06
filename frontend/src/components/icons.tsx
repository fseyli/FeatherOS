import { LINE_ICONS, iconStroke, type LineIconName } from "../lib/lineIcons";

// Older icon names used across the web UI, mapped onto the unified line set
// (design/icons/feather.icons.json). Any line icon name also works directly.
const ALIASES = {
  overview: "home",
  files: "folder",
  apps: "grid",
  storage: "disk",
  settings: "sliders",
  cpu: "chip",
  network: "globe",
  temperature: "temp",
  restart: "refresh",
  photos: "image",
  external: "ext",
  alertTriangle: "alert",
} as const satisfies Record<string, LineIconName>;

export type IconName = LineIconName | keyof typeof ALIASES;

export function resolveIcon(name: IconName): LineIconName {
  return (ALIASES as Record<string, LineIconName>)[name] ?? (name as LineIconName);
}

/** A Feather line icon. Stroke follows the size (16px 2.0, 18px 1.9, 20px+ 1.8). */
export function Icon({ name, size = 20, className = "", strokeWidth }: { name: IconName; size?: number; className?: string; strokeWidth?: number }) {
  return (
    <svg className={`ic ${className}`} width={size} height={size} viewBox="0 0 24 24" strokeWidth={strokeWidth ?? iconStroke(size)} aria-hidden="true">
      <path d={LINE_ICONS[resolveIcon(name)]} />
    </svg>
  );
}

/** The Feather mark: a notched feather with a cut-out shaft. `tone` picks the colour for dark or light grounds. */
export function FeatherMark({ size = 22, tone = "onDark", className = "" }: { size?: number; tone?: "onDark" | "onLight"; className?: string }) {
  const ink = tone === "onDark" ? "#FFFFFF" : "#16181D";
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" className={`transition-transform duration-300 ease-(--ease-feather) ${className}`} aria-hidden="true">
      <path
        fillRule="evenodd"
        fill={ink}
        d="M20.8 2.2C21 6 20.3 8.6 18.4 10.3L15.6 11.1 17.3 11.9C16.3 13.5 14.9 14.6 13 15.2L11.4 15.3 12.6 16.1C10.9 17.6 9 18 7.3 17.7 6.2 14.4 6.6 11.2 8.4 8.7L8.6 10.4 9.6 7.4C12.4 4.4 16.2 2.7 20.8 2.2ZM17.6 5.6C13.6 8.2 10.4 12.3 8.2 17.4L8.9 17.5C10.9 12.8 13.8 8.9 17.6 5.6Z"
      />
      <path fill={ink} d="M8.3 17.5 3.4 22.5 2.8 21.9 7.4 16.9Z" />
    </svg>
  );
}

export type { LineIconName };

/** v3 line icon (from the mockup icon set). Stroke 1.8, round caps, currentColor. */
export function LineIcon({ name, size = 20, className = "", strokeWidth }: { name: LineIconName; size?: number; className?: string; strokeWidth?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth ?? iconStroke(size)}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={`flex-none ${className}`}
      aria-hidden="true"
    >
      <path d={LINE_ICONS[name]} />
    </svg>
  );
}

/** The v3 logo: a line feather on a black rounded square. */
export function LogoTile({ size = 48, radius = 16, icon = 24 }: { size?: number; radius?: number; icon?: number }) {
  return (
    <span className="flex flex-none items-center justify-center bg-ink text-white" style={{ width: size, height: size, borderRadius: radius }}>
      <LineIcon name="feather" size={icon} strokeWidth={1.9} className="ic-feather-hover transition-transform duration-300" />
    </span>
  );
}

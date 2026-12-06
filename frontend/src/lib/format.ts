const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"] as const;

/** Bytes using binary multiples, e.g. `3.42 TB`. */
export function formatBytes(bytes: number, digits = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const exponent = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), UNITS.length - 1);
  const value = bytes / 1024 ** exponent;
  const shown = value >= 100 || exponent === 0 ? value.toFixed(0) : value.toFixed(digits);
  return `${shown} ${UNITS[exponent]}`;
}

/** Splits a byte count into value and unit so the unit can be styled apart. */
export function splitBytes(bytes: number, digits = 1): [string, string] {
  const [value, unit] = formatBytes(bytes, digits).split(" ");
  return [value ?? "0", unit ?? "B"];
}

export function formatRate(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

export function splitRate(bytesPerSecond: number): [string, string] {
  const [value, unit] = splitBytes(bytesPerSecond);
  return [value, `${unit}/s`];
}

export function formatPercent(value: number): string {
  return `${Math.round(Math.max(0, Math.min(100, value)))}%`;
}

export function formatUptime(seconds: number): string {
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  return `${minutes}m`;
}

export function greeting(date = new Date()): string {
  const hour = date.getHours();
  if (hour < 5) return "Good night";
  if (hour < 12) return "Good morning";
  if (hour < 18) return "Good afternoon";
  return "Good evening";
}

export function clamp(value: number, min = 0, max = 100): number {
  return Math.max(min, Math.min(max, value));
}

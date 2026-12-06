import { useSyncExternalStore } from "react";

export type Theme = "light" | "dark";

const KEY = "feather-theme";
const listeners = new Set<() => void>();

function read(): Theme {
  try {
    const saved = localStorage.getItem(KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Storage blocked: fall back to light.
  }
  return "light";
}

let current: Theme = read();

/** Apply the saved theme before React renders, so there is no flash. */
export function applyTheme(theme: Theme = current) {
  document.documentElement.dataset.theme = theme;
}

export function setTheme(theme: Theme) {
  current = theme;
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // Not persisted; still applies for this visit.
  }
  applyTheme(theme);
  listeners.forEach((fn) => fn());
}

export function toggleTheme() {
  setTheme(current === "dark" ? "light" : "dark");
}

export function useTheme(): Theme {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => current,
    () => "light",
  );
}

import { callBackend, isTauriRuntime } from "./bridge";
/** Appearance: follow Windows, or always light / always dark. Shared by the main window and the tray popup. */
export type ThemeChoice = "system" | "light" | "dark";
const KEY = "feather-theme";
const scheme = window.matchMedia("(prefers-color-scheme: dark)");

export function themeChoice(): ThemeChoice {
  const v = localStorage.getItem(KEY);
  return v === "light" || v === "dark" ? v : "system";
}

export function applyTheme() {
  const c = themeChoice();
  if (isTauriRuntime()) void callBackend("set_app_theme", { theme: c === "system" ? null : c }).catch(() => {});
  document.documentElement.dataset.theme = c === "system" ? (scheme.matches ? "dark" : "light") : c;
}

export function setThemeChoice(c: ThemeChoice) {
  if (c === "system") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, c);
  applyTheme();
}

export function watchTheme() {
  applyTheme();
  scheme.addEventListener("change", applyTheme);
  // The other window (main or tray popup) changed it.
  window.addEventListener("storage", (e) => e.key === KEY && applyTheme());
}

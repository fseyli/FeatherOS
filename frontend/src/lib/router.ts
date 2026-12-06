import { useSyncExternalStore } from "react";

export const ROUTES = ["overview", "files", "gallery", "movies", "music", "apps", "containers", "storage", "backup", "vms", "network", "monitor", "terminal", "settings"] as const;
export type Route = (typeof ROUTES)[number];

function segments(): string[] {
  return location.hash.replace(/^#\/?/, "").split("/").map((segment) => {
    try { return decodeURIComponent(segment); }
    catch { return segment; }
  });
}

function current(): Route {
  const name = segments()[0] ?? "";
  return (ROUTES as readonly string[]).includes(name) ? (name as Route) : "overview";
}

function subscribe(onChange: () => void) {
  window.addEventListener("hashchange", onChange);
  return () => window.removeEventListener("hashchange", onChange);
}

/** Hash-based routing keeps deep links working without server rewrites. */
export function useRoute(): Route {
  return useSyncExternalStore(subscribe, current, () => "overview");
}

/** Second path segment, e.g. the stack in `#/containers/jellyfin`. */
export function useRouteParam(): string | null {
  return useSyncExternalStore(subscribe, () => segments()[1] || null, () => null);
}

/** Everything after the route, e.g. `/Media/Movies` in `#/files/Media/Movies`. */
export function useRouteRest(): string {
  return useSyncExternalStore(subscribe, () => `/${segments().slice(1).filter(Boolean).join("/")}`, () => "/");
}

export function href(route: Route, param?: string): string {
  return param ? `#/${route}/${encodeURIComponent(param)}` : `#/${route}`;
}

export function filesHref(path: string): string {
  const parts = path.split("/").filter(Boolean).map(encodeURIComponent);
  return parts.length ? `#/files/${parts.join("/")}` : "#/files";
}

export function navigate(route: Route, param?: string) {
  location.hash = href(route, param);
}

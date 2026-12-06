/** WebSocket to the daemon on the same origin (the session cookie is sent). */
export function openSocket(path: string): WebSocket {
  const protocol = location.protocol === "https:" ? "wss" : "ws";
  return new WebSocket(`${protocol}://${location.host}/api${path}`);
}

/** Address of an app's web UI on this server. */
export function appUrl(port: number, scheme?: string | null, path?: string | null): string {
  // Apps from the server may have no scheme or path (null); never crash on that.
  const p = path || "/";
  const cleanPath = p.startsWith("/") ? p : `/${p}`;
  return `${scheme || "http"}://${location.hostname}:${port}${cleanPath}`;
}

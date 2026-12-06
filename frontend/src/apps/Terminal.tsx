import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal as XTerm } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { Notice } from "../components/ui";
import { api } from "../lib/api";
import { href, useRouteParam } from "../lib/router";
import { openSocket } from "../lib/socket";
import type { ContainerInfo } from "../lib/types";
import { useAuth } from "../store/auth";

type Status = "connecting" | "open" | "closed";

/** Ink-on-dark palette matching Feather's console panels. */
const THEME = {
  background: "#1B1D22",
  foreground: "#D5D7DC",
  cursor: "#8FD3C8",
  cursorAccent: "#1B1D22",
  selectionBackground: "#3A3F49",
  black: "#1B1D22",
  red: "#E8899B",
  green: "#8FD3C8",
  yellow: "#EDB283",
  blue: "#A9C0F5",
  magenta: "#BEB0F5",
  cyan: "#7FC7C1",
  white: "#D5D7DC",
  brightBlack: "#6F737C",
  brightRed: "#F2A9B7",
  brightGreen: "#A8DED5",
  brightYellow: "#F3C9A1",
  brightBlue: "#C3D3F8",
  brightMagenta: "#D3C8F8",
  brightCyan: "#9ED6D1",
  brightWhite: "#FFFFFF",
};

export function Terminal() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const container = useRouteParam();
  const host = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState<Status>("connecting");
  const [message, setMessage] = useState<string | null>(null);
  const [session, setSession] = useState(0);
  const [containers, setContainers] = useState<ContainerInfo[]>([]);
  const [fontSize, setFontSize] = useState(14);

  useEffect(() => {
    api<ContainerInfo[]>("/docker/containers")
      .then((list) => setContainers(list.filter((c) => c.state === "running")))
      .catch(() => setContainers([]));
  }, []);

  useEffect(() => {
    if (!host.current || !isAdmin) return;
    const term = new XTerm({
      fontFamily: 'ui-monospace, "SFMono-Regular", Menlo, Consolas, monospace',
      fontSize,
      lineHeight: 1.25,
      cursorBlink: true,
      scrollback: 5000,
      theme: THEME,
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon());
    term.open(host.current);
    fit.fit();
    term.focus();

    setStatus("connecting");
    setMessage(null);
    const query = new URLSearchParams({ cols: String(term.cols), rows: String(term.rows) });
    if (container) query.set("container", container);
    const ws = openSocket(`/terminal?${query}`);
    ws.binaryType = "arraybuffer";
    const decoder = new TextDecoder();

    ws.onopen = () => setStatus("open");
    ws.onmessage = (e) => {
      if (typeof e.data === "string") {
        const msg = JSON.parse(e.data) as { type: string; code?: number; message?: string };
        if (msg.type === "exit") setMessage(`The shell exited${msg.code ? ` with code ${msg.code}` : ""}.`);
        if (msg.type === "error") setMessage(msg.message ?? "The terminal could not start.");
        return;
      }
      term.write(decoder.decode(new Uint8Array(e.data as ArrayBuffer), { stream: true }));
    };
    ws.onclose = () => setStatus("closed");

    const input = term.onData((data) => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify({ type: "input", data })));
    const resize = term.onResize(({ cols, rows }) => ws.readyState === WebSocket.OPEN && ws.send(JSON.stringify({ type: "resize", cols, rows })));
    const observer = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        // The element is hidden while the page transitions.
      }
    });
    observer.observe(host.current);

    return () => {
      observer.disconnect();
      input.dispose();
      resize.dispose();
      ws.onclose = null;
      ws.close();
      term.dispose();
    };
  }, [container, session, isAdmin, fontSize]);

  const target = container ? containers.find((c) => c.id.startsWith(container) || c.name === container)?.name ?? container.slice(0, 12) : "Host";

  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Terminal</h1>
            <HelpButton topic="terminal" showDirectory />
            <span className={`chip ${status === "open" ? "bg-green-soft text-green-ink" : status === "connecting" ? "bg-amber-soft text-amber-ink" : "bg-slate-soft text-body"}`}>
              {status === "open" && <span className="live-dot" />}
              {status === "open" ? "Connected" : status === "connecting" ? "Connecting" : "Disconnected"}
            </span>
          </div>
          <p className="mt-1 text-sm text-muted">{container ? `Shell inside ${target}` : "Root shell on this server. Commands run with full privileges."}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <label className="pill flex h-11 items-center gap-2 px-4 text-[13px]">
            <Icon name="terminal" size={17} />
            <select
              aria-label="Shell"
              value={container ?? ""}
              onChange={(e) => (location.hash = e.target.value ? href("terminal", e.target.value) : href("terminal"))}
              className="bg-transparent font-medium outline-none"
            >
              <option value="">Host shell</option>
              {containers.map((c) => (
                <option key={c.id} value={c.id.slice(0, 12)}>
                  {c.name}
                </option>
              ))}
            </select>
          </label>
          <div className="seg" aria-label="Font size">
            <button type="button" aria-label="Smaller text" onClick={() => setFontSize((s) => Math.max(10, s - 1))}>
              A−
            </button>
            <button type="button" aria-label="Larger text" onClick={() => setFontSize((s) => Math.min(22, s + 1))}>
              A+
            </button>
          </div>
          <button type="button" className="btn" onClick={() => setSession((n) => n + 1)}>
            <Icon name="restart" size={17} /> New session
          </button>
        </div>
      </section>

      {!isAdmin ? (
        <Notice tone="warn">Only administrators can open a terminal.</Notice>
      ) : (
        <div className="animate-enter [animation-delay:.16s]">
          {message && (
            <div className="mb-3">
              <Notice tone={status === "closed" ? "info" : "error"}>{message}</Notice>
            </div>
          )}
          <div className="overflow-hidden rounded-[22px] border border-[#2A2D34] bg-[#1B1D22] p-3 shadow-[var(--shadow-lift)]">
            <div className="mb-2 flex items-center gap-1.5 px-1" aria-hidden="true">
              <span className="size-2.5 rounded-full bg-[#E8899B]" />
              <span className="size-2.5 rounded-full bg-[#EDB283]" />
              <span className="size-2.5 rounded-full bg-[#8FD3C8]" />
              <span className="ml-2 font-mono text-[11px] text-muted">{container ? `${target} · docker exec` : "root@server"}</span>
            </div>
            <div ref={host} className="h-[calc(100vh-280px)] min-h-[360px]" />
          </div>
        </div>
      )}
    </>
  );
}

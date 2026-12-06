import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { callBackend, type ClientStatePayload, type LiveStatusPayload } from "./lib/bridge";
import { LINE_ICONS, iconStroke, type LineIconName } from "./lib/lineIcons";

export function Icon({ name, size = 18, className = "", strokeWidth }: { name: LineIconName; size?: number; className?: string; strokeWidth?: number }) {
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

export function LogoTile({ size = 40, radius = 13, icon = 20 }: { size?: number; radius?: number; icon?: number }) {
  return (
    <span className="flex flex-none items-center justify-center bg-panel text-white" style={{ width: size, height: size, borderRadius: radius }}>
      <Icon name="feather" size={icon} strokeWidth={1.9} />
    </span>
  );
}

export type Tone = "lav" | "sage" | "sand" | "rose" | "sky" | "neutral";
const TONES: Record<Tone, string> = {
  lav: "bg-lav text-lav-ink",
  sage: "bg-sage text-sage-ink",
  sand: "bg-sand text-sand-ink",
  rose: "bg-rosetint text-rosetint-ink",
  sky: "bg-sky text-sky-ink",
  neutral: "bg-soft text-body",
};

export function IconTile({ name, tone = "neutral", size = 44, radius = 13, icon = 20 }: { name: LineIconName; tone?: Tone; size?: number; radius?: number; icon?: number }) {
  return (
    <span className={`flex flex-none items-center justify-center ${TONES[tone]}`} style={{ width: size, height: size, borderRadius: radius }}>
      <Icon name={name} size={icon} />
    </span>
  );
}

// ---------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------

type ToastMsg = { id: number; ok: boolean; text: string };
const toastListeners = new Set<(t: ToastMsg) => void>();
let toastId = 0;

export function toast(ok: boolean, text: string) {
  const t = { id: ++toastId, ok, text };
  toastListeners.forEach((fn) => fn(t));
}

export function Toasts() {
  const [items, setItems] = useState<ToastMsg[]>([]);
  useEffect(() => {
    const fn = (t: ToastMsg) => {
      setItems((cur) => [...cur.slice(-2), t]);
      window.setTimeout(() => setItems((cur) => cur.filter((x) => x.id !== t.id)), 4200);
    };
    toastListeners.add(fn);
    return () => {
      toastListeners.delete(fn);
    };
  }, []);
  return (
    <div className="pointer-events-none fixed right-0 bottom-4 left-0 z-50 flex flex-col items-center gap-2 px-4">
      {items.map((t) => (
        <div
          key={t.id}
          role="status"
          className={`toast-in pointer-events-auto flex max-w-[520px] items-center gap-2.5 rounded-full px-4 py-2.5 text-[13.5px] font-medium shadow-[var(--shadow-card)] ${
            t.ok ? "bg-panel text-white" : "bg-bad-soft text-bad"
          }`}
        >
          <Icon name={t.ok ? "check" : "alert"} size={16} />
          <span className="truncate">{t.text}</span>
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Server state shared by both windows
// ---------------------------------------------------------------------------

export function useServer(pollMs = 3000) {
  const [state, setState] = useState<ClientStatePayload | null>(null);
  const [live, setLive] = useState<LiveStatusPayload | null>(null);
  const [lastOnline, setLastOnline] = useState<number | null>(null);
  const timer = useRef<number | null>(null);

  const refreshState = useCallback(async () => {
    const s = await callBackend<ClientStatePayload>("get_state");
    setState(s);
    return s;
  }, []);

  const refreshLive = useCallback(async () => {
    try {
      const res = await callBackend<LiveStatusPayload>("fetch_live_status");
      setLive(res);
      if (res.telemetry) setLastOnline(Date.now());
    } catch {
      // A failed poll keeps the previous status.
    }
  }, []);

  useEffect(() => {
    void refreshState();
  }, [refreshState]);

  useEffect(() => {
    if (!state?.paired) return;
    void refreshLive();
    timer.current = window.setInterval(() => void refreshLive(), pollMs);
    return () => {
      if (timer.current) window.clearInterval(timer.current);
    };
  }, [state?.paired, pollMs, refreshLive]);

  const online = Boolean(live?.telemetry);
  return { state, setState, live, online, lastOnline, refreshState, refreshLive };
}

export function routeLabel(kind: string | undefined): string {
  if (kind === "lan") return "LAN";
  if (kind === "vpn") return "Remote";
  return "Offline";
}

export function Section({ title, action, children, className = "" }: { title: ReactNode; action?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={className}>
      <div className="mb-3 flex items-center justify-between gap-3">
        <h2 className="text-[18px] font-semibold tracking-[-0.01em]">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

export function greeting(d = new Date()): string {
  const h = d.getHours();
  return h < 5 ? "Good night" : h < 12 ? "Good morning" : h < 18 ? "Good afternoon" : "Good evening";
}

/** Counts a pre-formatted figure ("12.4", "1,024") to its new value instead of jumping. */
export function AnimatedFigure({ text }: { text: string }) {
  const target = Number(text.replace(/,/g, ""));
  const valid = text !== "" && Number.isFinite(target);
  const decimals = (text.split(".")[1] ?? "").length;
  const [shown, setShown] = useState(valid ? target : 0);
  const current = useRef(shown);
  useEffect(() => {
    if (!valid) return;
    const from = current.current;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (reduced || Math.abs(target - from) < 1e-9) {
      current.current = target;
      setShown(target);
      return;
    }
    const start = performance.now();
    let raf = 0;
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / 420);
      const v = from + (target - from) * (1 - Math.pow(1 - t, 3));
      current.current = v;
      setShown(v);
      if (t < 1) raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
    return () => cancelAnimationFrame(raf);
  }, [target, valid]);
  if (!valid) return <>{text}</>;
  const out = text.includes(",")
    ? shown.toLocaleString("en-US", { minimumFractionDigits: decimals, maximumFractionDigits: decimals })
    : shown.toFixed(decimals);
  return <span className="tabular">{out}</span>;
}

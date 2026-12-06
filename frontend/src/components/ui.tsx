import { AnimatePresence, motion } from "framer-motion";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { StackState } from "../lib/types";
import { FEATHER_EASE } from "../lib/motion";
import { Icon, resolveIcon } from "./icons";
import { IconSpot, SpotIllustration, type IllustrationKind } from "./Illustrations";
import { toast } from "./Toast";

/** Centered dialog with a dimmed backdrop. Escape and the backdrop close it. */
export function Modal({
  open,
  onClose,
  title,
  subtitle,
  width = 640,
  children,
  footer,
}: {
  open: boolean;
  onClose: () => void;
  title: ReactNode;
  subtitle?: ReactNode;
  width?: number;
  children: ReactNode;
  footer?: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("keydown", onKey);
    const previous = document.activeElement as HTMLElement | null;
    panel.current?.focus();
    const { overflow } = document.body.style;
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = overflow;
      previous?.focus();
    };
  }, [open, onClose]);

  const node = (
    <AnimatePresence>
      {open && (
        <motion.div
          className="fixed inset-0 z-50 flex items-end justify-center bg-ink/30 p-3 backdrop-blur-[4px] sm:items-center sm:p-6"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.18 }}
          onMouseDown={(e) => e.target === e.currentTarget && onClose()}
        >
          <motion.div
            ref={panel}
            role="dialog"
            aria-modal="true"
            tabIndex={-1}
            initial={{ opacity: 0, y: 20, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 12, scale: 0.97 }}
            transition={{ duration: 0.26, ease: FEATHER_EASE }}
            style={{ maxWidth: width }}
            className="flex max-h-[92vh] w-full flex-col overflow-hidden rounded-[28px] border border-line bg-surface shadow-[0_30px_60px_-30px_rgb(22_24_29/0.45)] outline-none"
          >
            <span className="mx-auto mt-2.5 h-1 w-10 flex-none rounded-full bg-line sm:hidden" aria-hidden="true" />
            <header className="flex items-start justify-between gap-4 border-b border-line-soft px-6 pt-4 pb-4 sm:pt-5">
              <div className="min-w-0">
                <h2 className="font-display text-lg font-bold">{title}</h2>
                {subtitle && <div className="mt-0.5 text-[13px] text-muted">{subtitle}</div>}
              </div>
              <button type="button" className="icon-btn -mt-1 -mr-2 size-9!" aria-label="Close" title="Close (Esc)" onClick={onClose}>
                <Icon name="close" size={18} />
              </button>
            </header>
            <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">{children}</div>
            {footer && <footer className="flex flex-wrap items-center justify-end gap-2.5 border-t border-line-soft px-6 py-4">{footer}</footer>}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );

  return typeof document !== "undefined" ? createPortal(node, document.body) : node;
}

/** App icon from its URL, falling back to a black tile with the initial. */
export function AppIcon({ src, name, size = 48, radius = 15 }: { src?: string | null; name: string; size?: number; radius?: number }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [src]);
  const style = { width: size, height: size, borderRadius: radius };
  if (src && !failed) {
    return (
      <span className="flex flex-none items-center justify-center overflow-hidden bg-subtle ring-1 ring-line ring-inset" style={style}>
        <img src={src} alt="" loading="lazy" className="size-full object-cover" onError={() => setFailed(true)} />
      </span>
    );
  }
  return (
    <span className="flex flex-none items-center justify-center bg-ink font-semibold tracking-tight text-white" style={{ ...style, fontSize: size * 0.4 }}>
      {name.trim().charAt(0).toUpperCase() || "?"}
    </span>
  );
}

const STATE_STYLE: Record<StackState | "exited" | "created" | "paused" | "restarting", { label: string; className: string; dot: string }> = {
  running: { label: "Running", className: "bg-green-soft text-green-ink", dot: "bg-green" },
  partial: { label: "Partly running", className: "bg-amber-soft text-amber-ink", dot: "bg-amber" },
  stopped: { label: "Stopped", className: "bg-slate-soft text-body", dot: "bg-muted/40" },
  exited: { label: "Exited", className: "bg-slate-soft text-body", dot: "bg-muted/40" },
  created: { label: "Created", className: "bg-slate-soft text-body", dot: "bg-muted/40" },
  paused: { label: "Paused", className: "bg-blue-soft text-blue", dot: "bg-blue" },
  restarting: { label: "Restarting", className: "bg-amber-soft text-amber-ink", dot: "bg-amber" },
  not_deployed: { label: "Not deployed", className: "bg-blue-soft text-blue", dot: "bg-blue" },
};

export function stateStyle(state: string) {
  return STATE_STYLE[state as keyof typeof STATE_STYLE] ?? { label: state, className: "bg-slate-soft text-body", dot: "bg-muted/40" };
}

export function StateChip({ state }: { state: string }) {
  const s = stateStyle(state);
  return (
    <span className={`chip ${s.className}`}>
      {state === "running" ? <span className="live-dot" /> : <span className={`size-1.5 rounded-full ${s.dot}`} />}
      {s.label}
    </span>
  );
}

export function Notice({ tone = "info", children }: { tone?: "info" | "warn" | "error" | "ok"; children: ReactNode }) {
  const styles = {
    info: { cls: "bg-blue-soft text-blue", icon: "info" as const },
    warn: { cls: "bg-amber-soft text-amber-ink", icon: "alertTriangle" as const },
    error: { cls: "bg-rose-soft text-rose", icon: "alertTriangle" as const },
    ok: { cls: "bg-green-soft text-green-ink", icon: "checkCircle" as const },
  };
  const s = styles[tone];
  return (
    <motion.div
      initial={{ opacity: 0, y: -4 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.2, ease: FEATHER_EASE }}
      className={`flex items-start gap-2.5 rounded-xl px-3.5 py-2.5 text-[13px] leading-relaxed ${s.cls}`}
    >
      <Icon name={s.icon} size={16} className="mt-0.5 shrink-0" />
      <div className="min-w-0 flex-1">{children}</div>
    </motion.div>
  );
}

export function Skeleton({ className = "" }: { className?: string }) {
  return <div className={`skeleton ${className}`} aria-hidden="true" />;
}

export function EmptyState({
  icon,
  illustration,
  title,
  children,
  action,
}: {
  icon: Parameters<typeof Icon>[0]["name"];
  illustration?: IllustrationKind;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex flex-col items-center gap-3 rounded-[22px] border border-dashed border-line bg-surface/50 px-6 py-11 text-center">
      {illustration ? (
        <SpotIllustration kind={illustration} />
      ) : (
        <IconSpot name={resolveIcon(icon)} />
      )}
      <div className="font-display text-base font-bold">{title}</div>
      {children && <p className="max-w-md text-[13px] text-muted">{children}</p>}
      {action}
    </div>
  );
}

export interface ConfirmRequest {
  title: string;
  body: ReactNode;
  confirmLabel: string;
  /** When set, the user must type this text to enable the button. */
  typed?: string;
  danger?: boolean;
  /** Optional checkbox passed to `run`. */
  option?: string;
  run: (option: boolean) => Promise<unknown>;
}

/** Confirmation for consequential actions, with optional typed confirmation. */
export function ConfirmDialog({ request, onClose }: { request: ConfirmRequest | null; onClose: () => void }) {
  const [typed, setTyped] = useState("");
  const [option, setOption] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setTyped("");
    setOption(false);
    setError(null);
  }, [request]);
  const ready = !request?.typed || typed === request.typed;
  const go = async () => {
    if (!request || !ready) return;
    setBusy(true);
    setError(null);
    try {
      await request.run(option);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Something went wrong");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open={request !== null}
      onClose={onClose}
      width={500}
      title={request?.title}
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className={`btn ${request?.danger ? "bg-rose!" : ""}`} disabled={busy || !ready} onClick={() => void go()}>
            {busy ? "Working…" : request?.confirmLabel}
          </button>
        </>
      }
    >
      <div className="flex flex-col gap-3 text-sm text-body">
        <div className="leading-relaxed">{request?.body}</div>
        {request?.option && (
          <label className="flex items-start gap-2.5 rounded-xl bg-subtle p-3 text-[13px]">
            <input type="checkbox" className="mt-0.5 size-4 accent-teal" checked={option} onChange={(e) => setOption(e.target.checked)} />
            {request.option}
          </label>
        )}
        {request?.typed && (
          <label className="field">
            Type <span className="font-mono font-semibold">{request.typed}</span> to confirm
            <input value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" spellCheck={false} />
          </label>
        )}
        {error && <Notice tone="error">{error}</Notice>}
      </div>
    </Modal>
  );
}

/** Terminal-style output panel with copy, line count, and auto-scroll controls. */
export function OutputConsole({ lines, height = 300 }: { lines: { stream: string; text: string }[]; height?: number }) {
  const ref = useRef<HTMLPreElement>(null);
  const [autoScroll, setAutoScroll] = useState(true);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const el = ref.current;
    if (el && autoScroll) el.scrollTop = el.scrollHeight;
  }, [lines, autoScroll]);

  const copyAll = async () => {
    if (lines.length === 0) return;
    try {
      await navigator.clipboard.writeText(lines.map((l) => l.text).join("\n"));
      setCopied(true);
      toast.ok("Copied console output to clipboard");
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      toast.error("Could not copy to clipboard");
    }
  };

  return (
    <div className="overflow-hidden rounded-2xl border border-[#2A2D36] bg-[#1B1D22]">
      <div className="flex items-center justify-between gap-2 border-b border-white/8 bg-[#14161B] px-3.5 py-2 text-[11.5px] text-[#9EA4B0]">
        <div className="flex items-center gap-2">
          <span className="size-2 rounded-full bg-teal" />
          <span className="font-medium text-[#D5D7DC]">Output</span>
          <span className="tabular rounded-full bg-white/8 px-2 py-0.5 text-[10.5px] text-[#9EA4B0]">
            {lines.length} {lines.length === 1 ? "line" : "lines"}
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => setAutoScroll((v) => !v)}
            className={`rounded-full px-2.5 py-1 text-[11px] font-medium transition-colors ${
              autoScroll ? "bg-white/12 text-white" : "text-[#9EA4B0] hover:bg-white/8 hover:text-white"
            }`}
          >
            {autoScroll ? "Follow: On" : "Follow: Off"}
          </button>
          <button
            type="button"
            onClick={() => void copyAll()}
            disabled={lines.length === 0}
            className="inline-flex items-center gap-1 rounded-full bg-white/8 px-2.5 py-1 text-[11px] font-medium text-[#D5D7DC] transition-colors hover:bg-white/15 hover:text-white disabled:opacity-40"
          >
            <Icon name={copied ? "check" : "copy"} size={12} />
            {copied ? "Copied" : "Copy"}
          </button>
        </div>
      </div>
      <pre
        ref={ref}
        onScroll={(e) => {
          const el = e.currentTarget;
          const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
          if (atBottom !== autoScroll) setAutoScroll(atBottom);
        }}
        style={{ height }}
        className="scroll-dark overflow-auto p-4 font-mono text-[12px] leading-relaxed whitespace-pre-wrap text-[#D5D7DC]"
      >
        {lines.length === 0 ? (
          <span className="text-muted">Waiting for output…</span>
        ) : (
          lines.map((line, i) => (
            <div key={i} className={line.stream === "stderr" ? "text-[#E8B4BE]" : line.stream === "info" ? "text-[#8FD3C8]" : ""}>
              {line.text}
            </div>
          ))
        )}
      </pre>
    </div>
  );
}

/**
 * Six-box one-time code entry. A single real input sits over the boxes, so
 * paste, autofill (autocomplete="one-time-code") and screen readers all work.
 */
export function CodeInput({
  value,
  onChange,
  length = 6,
  autoFocus,
  label,
  onComplete,
}: {
  value: string;
  onChange: (next: string) => void;
  length?: number;
  autoFocus?: boolean;
  label: string;
  onComplete?: (code: string) => void;
}) {
  const [focused, setFocused] = useState(false);
  const digits = value.replace(/\D/g, "").slice(0, length);
  return (
    <div className="relative flex gap-2" data-code-input>
      {Array.from({ length }, (_, i) => {
        const active = focused && (i === digits.length || (digits.length === length && i === length - 1));
        return (
          <span
            key={i}
            aria-hidden="true"
            className={`flex h-14 flex-1 items-center justify-center rounded-2xl border font-mono text-2xl font-semibold transition-[border-color,box-shadow,background] duration-(--d-fast) ${
              active ? "border-ink bg-surface shadow-[0_0_0_3px_var(--track)]" : digits[i] ? "border-line bg-surface" : "border-line bg-subtle"
            } ${i === length / 2 ? "ml-2" : ""}`}
          >
            {digits[i] ?? (active ? <span className="h-6 w-0.5 animate-pulse rounded bg-ink" /> : "")}
          </span>
        );
      })}
      <input
        type="text"
        inputMode="numeric"
        autoComplete="one-time-code"
        pattern={`\d{${length}}`}
        maxLength={length}
        required
        autoFocus={autoFocus}
        aria-label={label}
        className="absolute inset-0 h-full w-full cursor-text opacity-0"
        value={digits}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onChange={(e) => {
          const next = e.target.value.replace(/\D/g, "").slice(0, length);
          onChange(next);
          if (next.length === length) onComplete?.(next);
        }}
      />
    </div>
  );
}

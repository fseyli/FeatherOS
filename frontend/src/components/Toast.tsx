import { AnimatePresence, motion } from "framer-motion";
import { createPortal } from "react-dom";
import { create } from "zustand";
import { Icon, type IconName } from "./icons";

export type ToastTone = "ok" | "info" | "warn" | "error";

/** An optional button on the toast, e.g. Undo. Running it dismisses the toast. */
export interface ToastAction {
  label: string;
  run: () => unknown;
}

interface ToastItem {
  id: number;
  tone: ToastTone;
  text: string;
  duration: number;
  action?: ToastAction;
}

interface ToastStore {
  items: ToastItem[];
  push: (tone: ToastTone, text: string, duration?: number, action?: ToastAction) => void;
  dismiss: (id: number) => void;
}

let nextId = 1;

export const useToast = create<ToastStore>((set) => ({
  items: [],
  push: (tone, text, duration, action) => {
    const id = nextId++;
    // Toasts with an action stay longer so there is time to use it.
    const ms = duration ?? (action ? 6500 : 3600);
    set((s) => ({ items: [...s.items.slice(-3), { id, tone, text, duration: ms, action }] }));
    window.setTimeout(() => {
      set((s) => ({ items: s.items.filter((i) => i.id !== id) }));
    }, ms);
  },
  dismiss: (id) => set((s) => ({ items: s.items.filter((i) => i.id !== id) })),
}));

export const toast = {
  ok: (text: string, duration?: number) => useToast.getState().push("ok", text, duration),
  info: (text: string, duration?: number) => useToast.getState().push("info", text, duration),
  warn: (text: string, duration?: number) => useToast.getState().push("warn", text, duration),
  error: (text: string, duration?: number) => useToast.getState().push("error", text, duration),
  /** A toast with a button, e.g. `toast.action("ok", "Moved to Trash", { label: "Undo", run: restore })`. */
  action: (tone: ToastTone, text: string, action: ToastAction, duration?: number) => useToast.getState().push(tone, text, duration, action),
};

const STYLE: Record<ToastTone, { icon: IconName; chip: string; bar: string }> = {
  ok: { icon: "check", chip: "bg-green-soft text-green-ink", bar: "bg-green" },
  info: { icon: "info", chip: "bg-sky text-sky-ink", bar: "bg-sky-ink" },
  warn: { icon: "alertTriangle", chip: "bg-amber-soft text-amber-ink", bar: "bg-amber" },
  error: { icon: "alertTriangle", chip: "bg-rose-soft text-rose", bar: "bg-rose" },
};

export function ToastViewport() {
  const items = useToast((s) => s.items);
  const dismiss = useToast((s) => s.dismiss);

  const content = (
    <div
      aria-live="polite"
      className="pointer-events-none fixed right-5 bottom-5 z-50 flex w-[min(360px,calc(100vw-40px))] flex-col gap-2"
    >
      <AnimatePresence initial={false}>
        {items.map((item) => {
          const st = STYLE[item.tone];
          return (
            <motion.div
              key={item.id}
              layout
              initial={{ opacity: 0, y: 18, scale: 0.96 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: 10, scale: 0.96 }}
              transition={{ type: "spring", stiffness: 420, damping: 32 }}
              role={item.tone === "error" ? "alert" : "status"}
              className="pointer-events-auto relative overflow-hidden rounded-2xl border border-line bg-surface p-3 pr-2.5 shadow-[var(--shadow-lift)]"
            >
              <div className={item.tone === "error" ? "shake-once" : undefined}>
              <div className="flex items-center gap-2.5">
                <span className={`flex size-8 shrink-0 items-center justify-center rounded-xl ${st.chip}`}>
                  <Icon name={st.icon} size={16} className={item.tone === "ok" ? "ic-draw" : undefined} />
                </span>
                <p className="min-w-0 flex-1 text-[13px] leading-snug font-medium text-ink">{item.text}</p>
                {item.action && (
                  <button
                    type="button"
                    className="btn btn-sm btn-soft shrink-0"
                    onClick={() => {
                      dismiss(item.id);
                      void item.action!.run();
                    }}
                  >
                    {item.action.label}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => dismiss(item.id)}
                  aria-label="Dismiss notification"
                  className="icon-btn size-7! shrink-0 text-muted hover:text-ink"
                >
                  <Icon name="close" size={14} />
                </button>
              </div>
              </div>
              <motion.span
                initial={{ scaleX: 1 }}
                animate={{ scaleX: 0 }}
                transition={{ duration: item.duration / 1000, ease: "linear" }}
                className={`absolute right-0 bottom-0 left-0 h-[2px] origin-left opacity-45 ${st.bar}`}
              />
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );

  return typeof document !== "undefined" ? createPortal(content, document.body) : content;
}

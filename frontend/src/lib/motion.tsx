import { useEffect, useRef, useState } from "react";
import { EASE_OUT, MOTION } from "./motionTokens";

export { EASE_DRAWER, EASE_IN_OUT, EASE_OUT, MOTION } from "./motionTokens";

/** Standard Feather OS motion (design/tokens/feather.tokens.json): crisp ease-out, no wobble. */
export const FEATHER_EASE = EASE_OUT;
/** Page and panel entrance: fade with a 6px rise. */
export const PAGE_ENTER = { initial: { opacity: 0, y: 6 }, animate: { opacity: 1, y: 0 }, exit: { opacity: 0, y: -4 }, transition: { duration: MOTION.base, ease: EASE_OUT } };
export const FEATHER_SPRING = { type: "spring" as const, stiffness: 420, damping: 34 };
export const FEATHER_SPRING_SOFT = { type: "spring" as const, stiffness: 320, damping: 30 };

/**
 * Smoothly interpolates numeric telemetry values with `tabular-nums` so live
 * WebSocket updates glide instead of jumping abruptly.
 */
export function AnimatedNumber({
  value,
  format = (n) => Math.round(n).toString(),
  duration = 420,
  className = "",
}: {
  value: number;
  format?: (n: number) => string;
  duration?: number;
  className?: string;
}) {
  const [display, setDisplay] = useState(value);
  const currentRef = useRef(value);

  useEffect(() => {
    const startVal = currentRef.current;
    const delta = value - startVal;
    if (!Number.isFinite(delta) || Math.abs(delta) < 0.01) {
      currentRef.current = value;
      setDisplay(value);
      return;
    }
    const reduced =
      typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (reduced) {
      currentRef.current = value;
      setDisplay(value);
      return;
    }
    const startedAt = performance.now();
    let raf = 0;
    const tick = (now: number) => {
      const t = Math.min(1, (now - startedAt) / duration);
      const eased = 1 - Math.pow(1 - t, 3);
      const next = startVal + delta * eased;
      currentRef.current = next;
      setDisplay(next);
      if (t < 1) raf = requestAnimationFrame(tick);
      else currentRef.current = value;
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [value, duration]);

  return <span className={`tabular ${className}`}>{format(display)}</span>;
}

/**
 * Animates a pre-formatted figure such as "12.4" or "1,024", keeping its
 * decimals and grouping. Anything that is not a plain number is shown as is.
 */
export function AnimatedFigure({ text, className = "" }: { text: string; className?: string }) {
  const n = Number(text.replace(/,/g, ""));
  if (!text || !Number.isFinite(n)) return <span className={className}>{text}</span>;
  const decimals = (text.split(".")[1] ?? "").length;
  const grouped = text.includes(",");
  const format = (v: number) =>
    grouped ? v.toLocaleString("en-US", { minimumFractionDigits: decimals, maximumFractionDigits: decimals }) : v.toFixed(decimals);
  return <AnimatedNumber value={n} format={format} className={className} />;
}

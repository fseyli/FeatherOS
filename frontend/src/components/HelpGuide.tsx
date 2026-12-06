import { useState } from "react";
import { HELP_TOPICS, type HelpTopic } from "../lib/helpContent";
import { Icon } from "./icons";
import { Modal } from "./ui";

interface HelpButtonProps {
  /** Key in HELP_TOPICS (e.g. "overview", "storage", "firewall", "tripwires"). */
  topic: keyof typeof HELP_TOPICS | string;
  /** Compact size for card/section headers; default fits next to H1 page titles. */
  size?: "sm" | "md";
  /** Kept for older call sites; each button now explains only its own page. */
  showDirectory?: boolean;
  className?: string;
}

/**
 * The "!" guide button. Each button explains only its own page or feature,
 * in short plain sentences.
 */
export function HelpButton({ topic, size = "md", className = "" }: HelpButtonProps) {
  const [open, setOpen] = useState(false);
  const current: HelpTopic | undefined = HELP_TOPICS[topic];
  if (!current) return null;
  const sm = size === "sm";

  return (
    <>
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          setOpen(true);
        }}
        aria-label={`About ${current.title}`}
        title={`About ${current.title}`}
        className={`inline-flex shrink-0 items-center justify-center rounded-full bg-subtle font-semibold text-ink ring-1 ring-line transition-all duration-200 hover:bg-ink hover:text-white hover:ring-ink active:scale-95 ${
          sm ? "size-6 text-[12px]" : "size-8 text-[14px]"
        } ${className}`}
      >
        !
      </button>

      <Modal
        open={open}
        onClose={() => setOpen(false)}
        width={560}
        title={
          <span className="flex items-center gap-3">
            <span className="flex size-10 flex-none items-center justify-center rounded-[13px] bg-ink text-[17px] font-semibold text-white">!</span>
            <span className="flex min-w-0 flex-col leading-tight">
              <span className="text-[18px] font-semibold tracking-[-0.01em]">{current.title}</span>
              <span className="text-[12.5px] font-normal text-muted">{current.badge === "Page guide" ? "About this page" : "About this feature"}</span>
            </span>
          </span>
        }
        footer={
          <button type="button" className="btn btn-sm" onClick={() => setOpen(false)}>
            Got it
          </button>
        }
      >
        <div className="flex flex-col gap-5">
          <p className="text-[16px] leading-[1.55] text-ink">{current.summary}</p>

          <div>
            <div className="mb-2 text-[12px] font-semibold tracking-[0.06em] text-muted uppercase">What you can do</div>
            <ol className="flex flex-col">
              {current.items.map((item, i) => (
                <li key={item.label} className="flex items-start gap-3.5 border-t border-line py-3 first:border-t-0 first:pt-1">
                  <span className="mt-0.5 flex size-6 flex-none items-center justify-center rounded-full bg-subtle font-mono text-[12px] font-semibold text-ink">{i + 1}</span>
                  <div className="min-w-0 text-[14px] leading-relaxed">
                    <div className="font-semibold text-ink">{item.label}</div>
                    <p className="text-body">{item.desc}</p>
                  </div>
                </li>
              ))}
            </ol>
          </div>

          <div className="flex items-start gap-3 rounded-[18px] bg-ink px-4 py-3.5 text-[14px] leading-relaxed text-white">
            <Icon name="sparkles" size={17} className="mt-0.5 flex-none" />
            <p>
              <span className="font-semibold">When to use it. </span>
              <span className="text-white/80">{current.whenToUse}</span>
            </p>
          </div>

          {current.tip && (
            <div className="flex items-start gap-3 rounded-[18px] bg-amber-soft px-4 py-3.5 text-[14px] leading-relaxed text-amber-ink">
              <Icon name="alertTriangle" size={17} className="mt-0.5 flex-none" />
              <p>
                <span className="font-semibold">Good to know. </span>
                {current.tip}
              </p>
            </div>
          )}
        </div>
      </Modal>
    </>
  );
}

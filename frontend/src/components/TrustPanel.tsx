import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { href, type Route } from "../lib/router";
import { HelpButton } from "./HelpGuide";
import { Icon } from "./icons";

interface TrustItem {
  id: string;
  label: string;
  state: "ok" | "warn" | "critical";
  detail: string;
  route: Route;
}

interface TrustSummary {
  overall: "safe" | "attention" | "critical";
  items: TrustItem[];
}

export function TrustPanel() {
  const [data, setData] = useState<TrustSummary | null>(null);

  useEffect(() => {
    void api<TrustSummary>("/trust/summary")
      .then(setData)
      .catch(() => {});
  }, []);

  if (!data) return null;

  const pillClass =
    data.overall === "safe"
      ? "bg-green-soft text-green-ink"
      : data.overall === "critical"
        ? "bg-rose-soft text-rose"
        : "bg-amber-soft text-amber-ink";

  return (
    <section className="card mb-6 animate-enter p-4! [animation-delay:.12s]" aria-label="Server trust summary">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Icon name="shield" size={18} className="text-teal" />
          <h2 className="font-display text-sm font-bold">Server trust &amp; posture</h2>
          <HelpButton topic="trustPanel" size="sm" />
        </div>
        <span className={`chip ${pillClass}`}>
          {data.overall === "safe" ? "Protected" : data.overall === "critical" ? "Alert triggered" : "Needs attention"}
        </span>
      </div>
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
        {data.items.map((item) => {
          const dot = item.state === "ok" ? "bg-green" : item.state === "critical" ? "bg-rose" : "bg-amber";
          return (
            <a
              key={item.id}
              href={href(item.route)}
              className="group flex flex-col gap-1 rounded-2xl border border-line-soft bg-subtle/60 px-3.5 py-2.5 transition-all duration-200 hover:-translate-y-0.5 hover:border-teal/40 hover:bg-surface hover:shadow-[var(--shadow-card)]"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-ink">{item.label}</span>
                <span className="flex items-center gap-1.5">
                  <span className={`size-2 rounded-full ${dot}`} />
                  <Icon name="arrowUpRight" size={12} className="ic-arrow-nudge text-muted opacity-0 transition-opacity group-hover:opacity-100" />
                </span>
              </div>
              <span className="truncate text-xs text-muted">{item.detail}</span>
            </a>
          );
        })}
      </div>
    </section>
  );
}

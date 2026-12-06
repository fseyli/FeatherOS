import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { navigate, type Route } from "../lib/router";

interface OobeStep {
  id: string;
  title: string;
  detail: string;
  done: boolean;
  actionLabel: string;
  route: Route;
}

interface OobeStatus {
  dismissed: boolean;
  completedCount: number;
  totalCount: number;
  steps: OobeStep[];
}

/**
 * First-boot setup checklist card on the Overview (matching design/mockups/Install13FirstBoot.html).
 * Persists across reboots until every step is done or dismissed.
 */
export function OobeChecklist() {
  const [data, setData] = useState<OobeStatus | null>(null);
  const [expanded, setExpanded] = useState(true);

  const load = () => {
    void api<OobeStatus>("/oobe").then(setData).catch(() => {});
  };

  useEffect(() => {
    load();
  }, []);

  if (!data || data.dismissed || data.completedCount >= data.totalCount) {
    return null;
  }

  const pct = data.totalCount > 0 ? data.completedCount / data.totalCount : 0;
  const dash = `${(pct * 94.2).toFixed(1)} 94.2`;

  async function dismiss() {
    await api("/oobe/dismiss", { method: "POST" });
    setData((prev) => (prev ? { ...prev, dismissed: true } : prev));
  }

  async function markManual(id: string) {
    await api(`/oobe/complete/${id}`, { method: "POST" });
    load();
  }

  return (
    <section className="card mb-6 animate-enter [animation-delay:.12s]">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-center gap-3.5">
          <svg width="46" height="46" viewBox="0 0 36 36" aria-label={`${data.completedCount} of ${data.totalCount} done`}>
            <circle cx="18" cy="18" r="15" fill="none" stroke="var(--line)" strokeWidth="4" />
            <circle
              cx="18"
              cy="18"
              r="15"
              fill="none"
              stroke="var(--good-ink)"
              strokeWidth="4"
              strokeLinecap="round"
              strokeDasharray={dash}
              transform="rotate(-90 18 18)"
            />
          </svg>
          <div>
            <h2 className="font-display text-lg font-extrabold tracking-tight">Finish setting up your server</h2>
            <p className="text-xs text-muted">
              {data.completedCount} of {data.totalCount} steps done · stays here until completed or dismissed
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => setExpanded((e) => !e)}
          >
            {expanded ? "Hide" : "Show steps"}
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm text-muted"
            onClick={() => void dismiss()}
          >
            Dismiss
          </button>
        </div>
      </div>

      {expanded && (
        <div className="mt-4 grid grid-cols-1 gap-2.5 md:grid-cols-2">
          {data.steps.map((st) => (
            <div
              key={st.id}
              className={`flex items-center gap-3 rounded-2xl border px-3.5 py-3 ${
                st.done ? "border-line-soft bg-subtle/70 opacity-75" : "border-line bg-surface"
              }`}
            >
              <span
                className={`flex size-6 flex-none items-center justify-center rounded-full text-xs font-bold ${
                  st.done ? "bg-teal text-white" : "border border-line text-muted"
                }`}
              >
                {st.done ? "✓" : ""}
              </span>
              <div className="min-w-0 flex-1">
                <div className={`text-sm font-semibold ${st.done ? "line-through text-muted" : "text-ink"}`}>
                  {st.title}
                </div>
                <div className="truncate text-xs text-muted">{st.detail}</div>
              </div>
              {!st.done &&
                (st.id === "backup" ? (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => void markManual("backup")}
                  >
                    {st.actionLabel}
                  </button>
                ) : (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => navigate(st.route)}
                  >
                    {st.actionLabel}
                  </button>
                ))}
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

import type { ReactNode } from "react";
import { FeatherMark } from "../components/icons";

export const INSTALLER_STEPS = [
  { id: 1, title: "Welcome" },
  { id: 2, title: "Installation type" },
  { id: 3, title: "Hardware check" },
  { id: 4, title: "Power & device" },
  { id: 5, title: "System disk" },
  { id: 6, title: "Profiles & features" },
  { id: 7, title: "Data storage" },
  { id: 8, title: "Network" },
  { id: 9, title: "Account & security" },
  { id: 10, title: "Review & install" },
] as const;

export interface A11yPrefs {
  largeText: boolean;
  highContrast: boolean;
  screenReader: boolean;
}

interface ShellProps {
  version: string;
  step: number;
  title: ReactNode;
  subtitle?: ReactNode;
  titleRight?: ReactNode;
  remoteAvailable: boolean;
  a11y: A11yPrefs;
  onSelectStep: (step: number) => void;
  dock: ReactNode;
  children: ReactNode;
}

/**
 * Approved Feather Installer frame (light mode):
 * - Top row of 3 floating pills (Brand + version, Step N of 10 progress bar, Remote setup status)
 * - Page title row
 * - 250px | 1fr grid with the step list card BELOW the title, stretching to match content height
 * - Floating bottom dock
 */
export function InstallerShell({
  version,
  step,
  title,
  subtitle,
  titleRight,
  remoteAvailable,
  a11y,
  onSelectStep,
  dock,
  children,
}: ShellProps) {
  const current = INSTALLER_STEPS.find((s) => s.id === step) ?? INSTALLER_STEPS[0];
  const pct = Math.round((step / INSTALLER_STEPS.length) * 100);

  return (
    <div
      className={`min-h-screen bg-ground text-ink ${a11y.largeText ? "text-[112%]" : ""} ${
        a11y.highContrast ? "[&_.card]:border-ink/40 [&_.text-muted]:text-ink/80" : ""
      }`}
    >
      <div className="mx-auto max-w-[1280px] px-5 pt-5 pb-32 sm:px-6">
        {/* Top floating pill bar */}
        <header className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="pill flex h-14 items-center gap-2.5 pr-4 pl-2">
            <span className="flex size-10 items-center justify-center rounded-full bg-ink">
              <FeatherMark size={22} />
            </span>
            <span className="font-display text-[17px] font-extrabold tracking-tight">Feather Installer</span>
            <span className="chip bg-slate-soft text-body">{version}</span>
          </div>

          <div className="pill flex h-14 items-center gap-3.5 px-5">
            <span className="text-[13px] font-semibold">
              Step {step} of {INSTALLER_STEPS.length} · {current.title}
            </span>
            <span className="h-1.5 w-36 overflow-hidden rounded-full bg-slate-soft">
              <span
                className="block h-full rounded-full bg-teal transition-all duration-300"
                style={{ width: `${pct}%` }}
              />
            </span>
          </div>

          <div className="pill flex h-14 items-center gap-2 px-4 text-[13px] font-medium">
            <span className={`size-2 rounded-full ${remoteAvailable ? "bg-green" : "bg-muted"}`} />
            {remoteAvailable ? "Remote setup available" : "Local console only"}
          </div>
        </header>

        {/* Page title row — step card sits aligned below this */}
        <section className="mt-7 flex flex-wrap items-end justify-between gap-3.5">
          <div className="min-w-0">
            <h1 className="font-display text-[30px] leading-tight font-extrabold tracking-tight text-ink">
              {title}
            </h1>
            {subtitle && <p className="mt-1.5 max-w-2xl text-[15px] text-muted">{subtitle}</p>}
          </div>
          {titleRight}
        </section>

        {/* Aligned layout: 250px step card on the left, content on the right */}
        <div className="mt-5 grid grid-cols-1 items-stretch gap-5 lg:grid-cols-[250px_minmax(0,1fr)]">
          <nav
            className="card hidden flex-col gap-0.5 p-3 lg:flex"
            aria-label="Installation steps"
          >
            {INSTALLER_STEPS.map((item) => {
              const done = item.id < step;
              const active = item.id === step;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onSelectStep(item.id)}
                  aria-current={active ? "step" : undefined}
                  className={`flex h-10 items-center gap-3 rounded-xl px-3 text-left text-sm transition-colors ${
                    active
                      ? "bg-ink font-semibold text-white"
                      : done
                        ? "text-ink hover:bg-subtle"
                        : "text-muted hover:bg-subtle hover:text-ink"
                  }`}
                >
                  <span
                    className={`flex size-6 flex-none items-center justify-center rounded-full border text-xs font-semibold ${
                      active
                        ? "border-white bg-surface text-ink"
                        : done
                          ? "border-teal bg-teal text-white"
                          : "border-[#D5D7D1] text-muted"
                    }`}
                  >
                    {done ? "✓" : item.id}
                  </span>
                  <span className="truncate">{item.title}</span>
                </button>
              );
            })}

            <div className="mt-auto border-t border-line-soft px-3 pt-3.5 pb-1.5">
              <div className="text-xs font-semibold text-ink">Progress is saved</div>
              <div className="mt-0.5 text-xs leading-relaxed text-muted">
                Restart or reconnect and continue where you left off.
              </div>
            </div>
          </nav>

          <main className="flex min-w-0 flex-col gap-5">{children}</main>
        </div>
      </div>

      {/* Floating bottom dock */}
      <div className="fixed bottom-5 left-1/2 z-20 flex max-w-[calc(100%-24px)] -translate-x-1/2 items-center gap-2 rounded-full border border-line bg-surface py-2 pr-2 pl-4 shadow-[0_20px_40px_-18px_rgba(22,24,29,0.35)]">
        {dock}
      </div>
    </div>
  );
}

/** Light-mode pill toggle switch matching the approved installer mockups. */
export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative h-6 w-10 flex-none rounded-full transition-colors ${
        checked ? "bg-teal" : "bg-line"
      } ${disabled ? "opacity-50" : ""}`}
    >
      <span
        className={`absolute top-[3px] size-[18px] rounded-full bg-surface shadow transition-all ${
          checked ? "left-[19px]" : "left-[3px]"
        }`}
      />
    </button>
  );
}

export function fmtGiB(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i += 1;
  }
  return `${val >= 100 || i === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[i]}`;
}

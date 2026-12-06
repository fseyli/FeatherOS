import { AnimatePresence, motion } from "framer-motion";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../lib/api";
import { FEATHER_SPRING } from "../../lib/motion";
import { nativeApps, type NativeApp } from "../../lib/nativeApps";
import { navigate, type Route } from "../../lib/router";
import { useAuth } from "../../store/auth";
import { useStacks } from "../../store/stacks";
import { Icon, type IconName } from "../icons";
import { SpotIllustration } from "../Illustrations";
import { Modal } from "../ui";

interface SystemEventItem {
  id: number;
  ts: number;
  severity: "critical" | "warning" | "info";
  category: string;
  title: string;
  detail: string | null;
  acknowledged: boolean;
}

interface JobItem {
  stopped: boolean;
  cancelRequested: boolean;
  cancellable: boolean;
  id: string;
  kind: string;
  title: string;
  state: string;
  createdAt: number;
  error: string | null;
}

interface CommandItem {
  id: string;
  label: string;
  hint: string;
  icon: IconName;
  run: () => void;
}

export function NavExtras() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const stacks = useStacks((s) => s.stacks);

  // Command palette (Ctrl+K)
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);

  // Bell / Activity popover
  const [bellOpen, setBellOpen] = useState(false);
  const [bellTab, setBellTab] = useState<"alerts" | "jobs">("alerts");
  const [events, setEvents] = useState<SystemEventItem[]>([]);
  const [unread, setUnread] = useState(0);
  const [jobs, setJobs] = useState<JobItem[]>([]);
  const bellRef = useRef<HTMLDivElement>(null);

  const loadBell = useCallback(async () => {
    try {
      const [ev, jb] = await Promise.all([
        api<{ events: SystemEventItem[]; unread: number }>("/pulse/events"),
        api<JobItem[]>("/jobs?limit=20"),
      ]);
      setEvents(ev.events);
      setUnread(ev.unread);
      setJobs(jb);
    } catch {
      // ignore transient offline
    }
  }, []);

  // Poll every 30 s, or every 4 s while a job is running so its pill clears promptly.
  const anyRunning = jobs.some((j) => j.state === "running");
  useEffect(() => {
    void loadBell();
    const t = window.setInterval(() => void loadBell(), anyRunning ? 4_000 : 30_000);
    return () => window.clearInterval(t);
  }, [loadBell, anyRunning]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
        setQuery("");
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!bellOpen) return;
    void loadBell();
    const close = (e: MouseEvent | KeyboardEvent) => {
      if (e instanceof KeyboardEvent ? e.key === "Escape" : !bellRef.current?.contains(e.target as Node)) {
        setBellOpen(false);
      }
    };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", close);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", close);
    };
  }, [bellOpen, loadBell]);

  const commands = useMemo<CommandItem[]>(() => {
    const pages: { route: Route; label: string; hint: string; icon: IconName }[] = [
      { route: "overview", label: "Overview", hint: "Dashboard, widgets & Trust panel", icon: "overview" },
      ...Object.values<NativeApp>(nativeApps)
        .filter((app) => !app.admin || isAdmin)
        .map((app) => ({ route: app.id, label: app.name, hint: app.category, icon: app.icon })),
      { route: "apps", label: "App Store", hint: "Install CasaOS & Runtipi apps", icon: "apps" },
      { route: "containers", label: "Containers & Stacks", hint: "Compose editor, permissions & rollback", icon: "box" },
      { route: "storage", label: "Storage", hint: "ZFS pools, SMART disks, Btrfs/ext4/LUKS2", icon: "storage" },
      { route: "vms", label: "Virtualization (VMs)", hint: "KVM/libvirt VMs, GPUs & sysext modules", icon: "cpu" },
      { route: "network", label: "Network", hint: "Interfaces, Caddy reverse proxy & VPN", icon: "network" },
      { route: "monitor", label: "Monitor & Doctor", hint: "Pulse history, Power/UPS, Doctor & alerts", icon: "monitor" },
      { route: "settings", label: "Settings", hint: "Security, 2FA, Firewall, Flow, Mesh & Lab", icon: "settings" },
    ];
    if (isAdmin) {
      pages.push({ route: "terminal", label: "Web Terminal", hint: "Host PTY shell via feather-agent", icon: "terminal" });
    }
    const items: CommandItem[] = pages.map((p) => ({
      id: `page:${p.route}`,
      label: p.label,
      hint: p.hint,
      icon: p.icon,
      run: () => {
        navigate(p.route);
        setPaletteOpen(false);
      },
    }));
    for (const s of stacks) {
      items.push({
        id: `stack:${s.name}`,
        label: s.app.title || s.name,
        hint: `Stack (${s.state})`,
        icon: "box",
        run: () => {
          navigate("containers", s.name);
          setPaletteOpen(false);
        },
      });
    }
    return items;
  }, [isAdmin, stacks]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands.slice(0, 12);
    return commands.filter((c) => c.label.toLowerCase().includes(q) || c.hint.toLowerCase().includes(q)).slice(0, 12);
  }, [commands, query]);

  const runningJobs = jobs.filter((j) => j.state === "running").length;

  return (
    <>
      <div className="flex shrink-0 items-center gap-2">
        <AnimatePresence>
          {runningJobs > 0 && (
            <motion.button
              type="button"
              initial={{ opacity: 0, scale: 0.9 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.9 }}
              transition={{ duration: 0.18 }}
              className="pill hidden h-11 items-center gap-2 px-4 text-[13px] font-semibold text-ink sm:flex"
              title="Background jobs"
              onClick={() => {
                setBellTab("jobs");
                setBellOpen(true);
              }}
            >
              <Icon name="refresh" size={15} className="ic-spin text-green-ink" />
              <span className="tabular">{runningJobs}</span> running
            </motion.button>
          )}
        </AnimatePresence>
        <button
          type="button"
          className="pill flex size-11 items-center justify-center text-ink transition-transform active:scale-95"
          aria-label="Search (Ctrl+K)"
          title="Search (Ctrl+K)"
          onClick={() => {
            setQuery("");
            setPaletteOpen(true);
          }}
        >
          <Icon name="search" size={17} />
        </button>

        <div ref={bellRef} className="relative">
          <button
            type="button"
            className="pill relative flex size-11 items-center justify-center text-ink transition-transform active:scale-95"
            aria-label={`Notifications and activity (${unread} unread)`}
            aria-expanded={bellOpen}
            title="Alerts & background jobs"
            onClick={() => setBellOpen((o) => !o)}
          >
            <Icon name="bell" size={18} className={unread > 0 ? "ic-bell-chime" : ""} />
            {(unread > 0 || runningJobs > 0) && (
              <span
                className={`absolute top-2.5 right-2.5 size-2.5 rounded-full border-2 border-surface ${
                  unread > 0 ? "bg-amber" : "bg-green"
                }`}
              />
            )}
          </button>

          <AnimatePresence>
            {bellOpen && (
              <motion.div
                initial={{ opacity: 0, y: -6, scale: 0.97 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: -6, scale: 0.97 }}
                transition={{ duration: 0.16 }}
                className="absolute right-0 z-30 mt-2 w-[340px] origin-top-right rounded-[22px] bg-surface p-3 shadow-[var(--shadow-lift)]"
              >
                <div className="mb-2.5 flex items-center justify-between gap-2">
                  <div className="flex flex-1 gap-1 rounded-full bg-subtle p-0.5 text-xs">
                    {(["alerts", "jobs"] as const).map((tab) => {
                      const selected = bellTab === tab;
                      return (
                        <button
                          key={tab}
                          type="button"
                          onClick={() => setBellTab(tab)}
                          className={`relative flex-1 rounded-full py-1.5 font-semibold transition-colors ${
                            selected ? "text-white" : "text-body hover:text-ink"
                          }`}
                        >
                          {selected && (
                            <motion.span
                              layoutId="bell-tab"
                              transition={FEATHER_SPRING}
                              className="absolute inset-0 rounded-full bg-ink"
                            />
                          )}
                          <span className="relative tabular">
                            {tab === "alerts"
                              ? `Alerts${unread > 0 ? ` (${unread})` : ""}`
                              : `Jobs${runningJobs > 0 ? ` (${runningJobs})` : ""}`}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {bellTab === "alerts" ? (
                  <div className="flex max-h-72 flex-col gap-2 overflow-y-auto">
                    {isAdmin && unread > 0 && (
                      <button
                        type="button"
                        className="self-end text-xs font-semibold text-teal hover:underline"
                        onClick={async () => {
                          await api("/pulse/events/ack-all", { method: "POST" });
                          await loadBell();
                        }}
                      >
                        Acknowledge all
                      </button>
                    )}
                    {events.length === 0 ? (
                      <div className="flex flex-col items-center gap-1.5 py-5 text-center">
                        <SpotIllustration kind="caughtUp" />
                        <p className="text-xs font-semibold text-ink">All caught up</p>
                        <p className="text-[11px] text-muted">No server alerts recorded.</p>
                      </div>
                    ) : (
                      events.slice(0, 8).map((ev) => (
                        <div key={ev.id} className={`rounded-xl bg-subtle/70 p-2.5 text-xs ${ev.acknowledged ? "opacity-60" : ""}`}>
                          <div className="flex items-center justify-between gap-2">
                            <span
                              className={`chip h-5! px-2! text-[11px]! ${
                                ev.severity === "critical"
                                  ? "bg-rose-soft text-rose"
                                  : ev.severity === "warning"
                                    ? "bg-amber-soft text-amber-ink"
                                    : "bg-blue-soft text-blue"
                              }`}
                            >
                              {ev.severity}
                            </span>
                            {isAdmin && !ev.acknowledged && (
                              <button
                                type="button"
                                className="text-[11px] font-semibold text-teal hover:underline"
                                onClick={async () => {
                                  await api(`/pulse/events/${ev.id}/ack`, { method: "POST" });
                                  await loadBell();
                                }}
                              >
                                Ack
                              </button>
                            )}
                          </div>
                          <div className="mt-1 font-semibold text-ink">{ev.title}</div>
                          {ev.detail && <div className="mt-0.5 line-clamp-2 text-muted">{ev.detail}</div>}
                        </div>
                      ))
                    )}
                  </div>
                ) : (
                  <div className="flex max-h-72 flex-col gap-2 overflow-y-auto">
                    {jobs.length === 0 ? (
                      <p className="py-6 text-center text-xs text-muted">No recent background jobs.</p>
                    ) : (
                      jobs.slice(0, 10).map((j) => (
                        <div key={j.id} className="rounded-xl bg-subtle/70 p-2.5 text-xs">
                          <div className="flex items-center justify-between gap-2">
                            <span className="truncate font-semibold text-ink">{j.title}</span>
                            <span
                              className={`chip h-5! px-2! text-[11px]! ${
                                j.state === "running"
                                  ? "bg-blue-soft text-blue"
                                  : j.state === "succeeded"
                                    ? "bg-green-soft text-green-ink"
                                    : "bg-rose-soft text-rose"
                              }`}
                            >
                              {j.stopped ? "Stopped" : j.state === "running" && j.cancelRequested ? "Cancellation requested" : j.state}
                            </span>
                          </div>
                          {j.error && <div className="mt-1 truncate text-rose">{j.error}</div>}
                          {isAdmin && j.cancellable && !j.cancelRequested && j.state === "running" && (
                            <button
                              type="button"
                              className="mt-1.5 text-[11px] font-semibold text-rose hover:underline"
                              onClick={async () => {
                                await api(`/jobs/${encodeURIComponent(j.id)}/cancel`, { method: "POST" });
                                await loadBell();
                              }}
                            >
                              Stop after current step
                            </button>
                          )}
                        </div>
                      ))
                    )}
                  </div>
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      {/* Command Palette Modal */}
      <Modal
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        width={540}
        title="Quick jump"
        subtitle="Use ↑↓ and Enter to jump to any page or installed app"
      >
        <div className="flex flex-col gap-3">
          <div className="flex items-center gap-2 rounded-2xl border border-line bg-subtle px-3.5 py-2.5 transition-colors focus-within:border-ink focus-within:bg-surface">
            <Icon name="search" size={17} className="text-muted" />
            <input
              autoFocus
              role="combobox"
              aria-expanded="true"
              aria-controls="palette-list"
              aria-activedescendant={filtered[activeIdx] ? `palette-${filtered[activeIdx]!.id}` : undefined}
              aria-label="Search pages and apps"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setActiveIdx(0);
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setActiveIdx((i) => (filtered.length ? (i + 1) % filtered.length : 0));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setActiveIdx((i) => (filtered.length ? (i - 1 + filtered.length) % filtered.length : 0));
                } else if (e.key === "Enter" && filtered[activeIdx]) {
                  e.preventDefault();
                  filtered[activeIdx]!.run();
                }
              }}
              placeholder="Type a page or app name…"
              className="w-full bg-transparent text-sm text-ink outline-none placeholder:text-muted"
            />
            <kbd className="hidden rounded-md border border-line bg-surface px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted sm:inline">
              ESC
            </kbd>
          </div>
          <div id="palette-list" role="listbox" aria-label="Results" className="flex max-h-80 flex-col gap-0.5 overflow-y-auto">
            {filtered.length === 0 ? (
              <div className="flex flex-col items-center gap-2 py-7 text-center">
                <SpotIllustration kind="noResults" />
                <p className="text-sm font-semibold text-ink">No matches found</p>
                <p className="text-xs text-muted">Try searching for Files, Containers, Storage, or an installed stack.</p>
              </div>
            ) : (
              filtered.map((item, idx) => {
                const selected = idx === activeIdx;
                const group = item.id.startsWith("stack:") ? "Installed stacks" : "Pages";
                const prevGroup = idx > 0 ? (filtered[idx - 1]!.id.startsWith("stack:") ? "Installed stacks" : "Pages") : null;
                return (
                  <Fragment key={item.id}>
                    {group !== prevGroup && (
                      <div className="px-2.5 pt-2 pb-1 text-[11px] font-semibold tracking-wide text-muted uppercase" role="presentation">
                        {group}
                      </div>
                    )}
                    <button
                      id={`palette-${item.id}`}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      tabIndex={-1}
                      ref={selected ? (el) => el?.scrollIntoView({ block: "nearest" }) : undefined}
                      onMouseEnter={() => setActiveIdx(idx)}
                      onClick={item.run}
                      className={`group flex items-center gap-3 rounded-xl px-2.5 py-2 text-left transition-colors duration-(--d-fast) ${
                        selected ? "bg-subtle text-ink" : "hover:bg-subtle/70"
                      }`}
                    >
                      <span
                        className={`flex size-9 flex-none items-center justify-center rounded-xl transition-colors duration-(--d-fast) ${
                          selected ? "bg-ink text-surface" : "bg-subtle text-ink"
                        }`}
                      >
                        <Icon name={item.icon} size={17} />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="text-sm font-semibold text-ink">{item.label}</div>
                        <div className="truncate text-xs text-muted">{item.hint}</div>
                      </div>
                      {selected && (
                        <kbd className="rounded-md border border-line bg-surface px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted">
                          ↵
                        </kbd>
                      )}
                    </button>
                  </Fragment>
                );
              })
            )}
          </div>
        </div>
      </Modal>
    </>
  );
}

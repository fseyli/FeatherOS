import { AnimatePresence, motion } from "framer-motion";
import { UserAvatar } from "../UserAvatar";
import { useEffect, useRef, useState } from "react";
import { href, type Route } from "../../lib/router";
import { toggleTheme, useTheme } from "../../lib/theme";
import { useAuth } from "../../store/auth";
import { useStacks } from "../../store/stacks";
import { useTelemetry } from "../../store/telemetry";
import { Icon, LogoTile } from "../icons";
import { NavExtras } from "./NavExtras";

const LINKS: { route: Route; label: string }[] = [
  { route: "overview", label: "Overview" },
  { route: "files", label: "Files" },
  { route: "apps", label: "Apps" },
  { route: "containers", label: "Containers" },
  { route: "storage", label: "Storage" },
  { route: "backup", label: "Backup" },
  { route: "vms", label: "VMs" },
  { route: "network", label: "Network" },
  { route: "monitor", label: "Monitor" },
  { route: "settings", label: "Settings" },
];

export function initials(name: string): string {
  const parts = name.split(/(?=[A-Z])|[._\-\s]+/).filter(Boolean);
  const letters = parts.length > 1 ? `${parts[0]![0]}${parts[1]![0]}` : name.slice(0, 2);
  return letters.toUpperCase();
}

export function MoonIcon({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z" />
    </svg>
  );
}

export function SunIcon({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
    </svg>
  );
}

/** W0 — the shared top bar: logo + server, pill navigation, search, alerts and account. */
export function FloatingNav({ route }: { route: Route }) {
  const user = useAuth((s) => s.user);
  const logout = useAuth((s) => s.logout);
  const connection = useTelemetry((s) => s.connection);
  const hostname = useTelemetry((s) => s.snapshot?.host.hostname);
  const appCount = useStacks((s) => s.stacks.length);
  const theme = useTheme();
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const navRef = useRef<HTMLElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const close = (event: MouseEvent | KeyboardEvent) => {
      if (event instanceof KeyboardEvent ? event.key === "Escape" : !menuRef.current?.contains(event.target as Node)) {
        setMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", close);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", close);
    };
  }, [menuOpen]);

  // Keep the active link visible when the nav scrolls sideways on small screens.
  useEffect(() => {
    const nav = navRef.current;
    const active = nav?.querySelector<HTMLElement>("[aria-current='page']");
    if (nav && active && nav.scrollWidth > nav.clientWidth) {
      nav.scrollTo({ left: active.offsetLeft - nav.clientWidth / 2 + active.clientWidth / 2, behavior: "smooth" });
    }
  }, [route]);

  const live = connection === "live";

  return (
    <header className="relative z-30 grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-3 min-[1240px]:grid-cols-[auto_minmax(0,1fr)_auto]">
      <a href={href("overview")} aria-label="Feather OS overview" className="group flex min-w-0 items-center gap-3">
        <LogoTile />
        <span className="flex min-w-0 flex-col leading-tight">
          <span className="text-[19px] font-bold tracking-[-0.02em] text-ink">Feather</span>
          <span className="flex items-center gap-1.5 text-[13px] text-muted" title={live ? "Connected" : "Reconnecting"}>
            <span className={`size-1.5 flex-none rounded-full ${live ? "bg-green" : "bg-amber"}`} />
            <span className="max-w-[150px] truncate">{hostname ?? "Connecting…"}</span>
            <Icon name="chevronDown" size={13} />
          </span>
        </span>
      </a>

      <div className="flex items-center justify-end gap-2 min-[1240px]:order-3">
        <NavExtras />
        <div ref={menuRef} className="relative">
          <button
            type="button"
            aria-label={`Account: ${user?.username ?? ""}`}
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen((open) => !open)}
            className="flex size-11 items-center justify-center rounded-full border-[3px] border-surface shadow-[var(--shadow-float)] transition-transform active:scale-95"
          >
            <UserAvatar size={38} />
          </button>
          <AnimatePresence>
            {menuOpen && (
              <motion.div
                role="menu"
                initial={{ opacity: 0, y: -6, scale: 0.96 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: -6, scale: 0.96 }}
                transition={{ duration: 0.22, ease: [0.23, 1, 0.32, 1] }}
                className="absolute right-0 z-20 mt-2 w-60 origin-top-right rounded-[22px] bg-surface p-1.5 shadow-[var(--shadow-lift)]"
              >
                <div className="flex items-center gap-3 px-3 pt-2 pb-2.5">
                  <UserAvatar size={40} />
                  <div className="min-w-0">
                  <div className="truncate text-sm font-semibold text-ink">{user?.username}</div>
                  <div className="truncate text-xs text-muted">
                    {user?.role === "admin" ? "Administrator" : "Member"}
                    {hostname ? ` · ${hostname}` : ""}
                  </div>
                  </div>
                </div>
                {user?.role === "admin" && (
                  <a role="menuitem" href={href("terminal")} onClick={() => setMenuOpen(false)} className="menu-item">
                    <Icon name="terminal" size={17} /> Terminal
                  </a>
                )}
                <button role="menuitem" type="button" className="menu-item" onClick={() => toggleTheme()}>
                  {theme === "dark" ? <SunIcon size={17} /> : <MoonIcon size={17} />}
                  {theme === "dark" ? "Light mode" : "Dark mode"}
                </button>
                <a role="menuitem" href={href("settings", "account")} onClick={() => setMenuOpen(false)} className="menu-item">
                  <Icon name="settings" size={17} /> Account settings
                </a>
                <button role="menuitem" type="button" onClick={() => void logout()} className="menu-item danger">
                  <Icon name="logout" size={17} /> Sign out
                </button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      <nav
        ref={navRef}
        aria-label="Primary"
        className="no-scrollbar col-span-2 flex min-w-0 items-center gap-0.5 overflow-x-auto rounded-full bg-surface p-[5px] shadow-[var(--shadow-float)] min-[1240px]:order-2 min-[1240px]:col-span-1 min-[1240px]:mx-auto min-[1240px]:max-w-full"
      >
        {LINKS.map((link) => {
          const active = link.route === route;
          return (
            <a
              key={link.route}
              href={href(link.route)}
              aria-current={active ? "page" : undefined}
              className={`relative flex h-[42px] flex-none items-center gap-1.5 rounded-full px-4 text-[14px] whitespace-nowrap transition-colors duration-150 ${
                active ? "font-semibold text-white" : "font-medium text-body hover:text-ink"
              }`}
            >
              {active && (
                <motion.span
                  layoutId="nav-active"
                  className="absolute inset-0 rounded-full bg-ink"
                  transition={{ type: "spring", stiffness: 460, damping: 36 }}
                />
              )}
              <span className="relative">{link.label}</span>
              {link.route === "apps" && appCount > 0 && (
                <span
                  className={`tabular relative rounded-full px-1.5 text-[11px] leading-[18px] font-semibold ${
                    active ? "bg-white/20 text-white" : "bg-slate-soft text-body"
                  }`}
                >
                  {appCount}
                </span>
              )}
            </a>
          );
        })}
      </nav>
    </header>
  );
}

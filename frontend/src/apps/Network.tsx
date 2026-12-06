import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Icon, type IconName } from "../components/icons";
import { HelpButton } from "../components/HelpGuide";
import { ConfirmDialog, EmptyState, Modal, Notice, type ConfirmRequest } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { splitRate } from "../lib/format";
import { useTelemetry } from "../store/telemetry";
import { useAuth } from "../store/auth";
import { stackTitle, stackWebPort, useStacks } from "../store/stacks";

type Tab = "interfaces" | "proxy" | "vpn";

interface InterfaceConfig {
  mode: "dhcp" | "static";
  address?: string | null;
  gateway?: string | null;
  dns: string[];
}

interface Iface {
  name: string;
  mac: string;
  addresses: string[];
  primary: boolean;
  rxBps: number;
  txBps: number;
  config: InterfaceConfig | null;
}

interface NetworkOverview {
  manager: string;
  editable: boolean;
  interfaces: Iface[];
  gateway: string | null;
  dns: string[];
  pending: { iface: string; secondsLeft: number } | null;
}

interface ProxyRoute {
  id: number;
  domain: string;
  upstream: string;
  tls: "auto" | "internal" | "off";
  enabled: boolean;
}

interface ProxyOverview {
  caddyReachable: boolean;
  caddyVersion: string | null;
  acmeEmail: string | null;
  routes: ProxyRoute[];
}

interface VpnOverview {
  tailscale: { installed: boolean; state: string | null; hostname: string | null; dnsName: string | null; ips: string[]; authUrl: string | null };
  wireguard: { installed: boolean; tunnels: { name: string; active: boolean; enabled: boolean }[] };
}

const PENDING_KEY = "feather.network.pending";

// ---------------------------------------------------------------------------
// Interfaces
// ---------------------------------------------------------------------------

function InterfaceModal({ iface, onClose, onApplied }: { iface: Iface | null; onClose: () => void; onApplied: (token: string, address: string | null) => void }) {
  const [cfg, setCfg] = useState<InterfaceConfig>({ mode: "dhcp", dns: [] });
  const [dns, setDns] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!iface) return;
    const v4 = iface.addresses.find((a) => a.includes("."));
    const current = iface.config ?? { mode: "dhcp" as const, address: v4 ? `${v4}/24` : "", gateway: "", dns: [] };
    setCfg({ ...current, address: current.address ?? (v4 ? `${v4}/24` : "") });
    setDns(current.dns.join(", "));
    setError(null);
  }, [iface]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!iface) return;
    setBusy(true);
    setError(null);
    try {
      const body = { ...cfg, dns: dns.split(/[\s,]+/).filter(Boolean) };
      const res = await api<{ token: string }>(`/network/interfaces/${encodeURIComponent(iface.name)}`, { method: "PUT", body });
      onApplied(res.token, cfg.mode === "static" ? (cfg.address ?? "").split("/")[0] ?? null : null);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={iface !== null}
      onClose={onClose}
      width={540}
      title={`Configure ${iface?.name ?? ""}`}
      subtitle="Changes apply now and are undone after two minutes unless you keep them."
      footer={
        <button type="submit" form="iface-form" className="btn" disabled={busy} aria-busy={busy}>
          {busy ? "Applying…" : "Apply"}
        </button>
      }
    >
      <form id="iface-form" onSubmit={submit} className="flex flex-col gap-4">
        <div className="seg self-start" role="radiogroup" aria-label="Address mode">
          <button type="button" aria-pressed={cfg.mode === "dhcp"} onClick={() => setCfg((c) => ({ ...c, mode: "dhcp" }))}>
            Automatic (DHCP)
          </button>
          <button type="button" aria-pressed={cfg.mode === "static"} onClick={() => setCfg((c) => ({ ...c, mode: "static" }))}>
            Static address
          </button>
        </div>
        {cfg.mode === "static" && (
          <div className="grid gap-4 sm:grid-cols-2">
            <label className="field">
              Address / prefix
              <input required value={cfg.address ?? ""} onChange={(e) => setCfg((c) => ({ ...c, address: e.target.value }))} placeholder="192.168.1.20/24" />
            </label>
            <label className="field">
              Gateway
              <input value={cfg.gateway ?? ""} onChange={(e) => setCfg((c) => ({ ...c, gateway: e.target.value }))} placeholder="192.168.1.1" />
            </label>
          </div>
        )}
        <label className="field">
          DNS servers {cfg.mode === "dhcp" && "(optional)"}
          <input value={dns} onChange={(e) => setDns(e.target.value)} placeholder="1.1.1.1, 9.9.9.9" />
        </label>
        <Notice tone="info">If the new settings make the server unreachable, it goes back to the current ones by itself after two minutes.</Notice>
        {error && <Notice tone="error">{error}</Notice>}
      </form>
    </Modal>
  );
}

function PendingBanner({ onDone }: { onDone: () => void }) {
  const [pending, setPending] = useState<{ token: string; address: string | null; until: number } | null>(() => {
    try {
      return JSON.parse(sessionStorage.getItem(PENDING_KEY) ?? "null") as { token: string; address: string | null; until: number } | null;
    } catch {
      return null;
    }
  });
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    const sync = () => {
      try {
        setPending(JSON.parse(sessionStorage.getItem(PENDING_KEY) ?? "null"));
      } catch {
        setPending(null);
      }
    };
    window.addEventListener("feather-network-pending", sync);
    return () => {
      window.clearInterval(id);
      window.removeEventListener("feather-network-pending", sync);
    };
  }, []);
  if (!pending) return null;
  const left = Math.max(0, Math.round((pending.until - now) / 1000));
  const clear = () => {
    try {
      sessionStorage.removeItem(PENDING_KEY);
    } catch {
      // ignore
    }
    setPending(null);
    onDone();
  };
  if (left === 0) {
    return (
      <Notice tone="warn">
        The network change was not confirmed in time and has been undone.{" "}
        <button type="button" className="font-semibold underline" onClick={clear}>
          Dismiss
        </button>
      </Notice>
    );
  }
  const keep = async () => {
    await fetch(`/api/network/confirm?token=${pending.token}`, { method: "POST" }).catch(() => undefined);
    clear();
  };
  const newUrl = pending.address ? `${location.protocol}//${pending.address}:${location.port}/api/network/confirm?token=${pending.token}` : null;
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-[22px] border border-amber/40 bg-amber-soft p-4 text-[13px] text-amber-ink">
      <Icon name="clock" size={20} />
      <div className="min-w-[220px] flex-1">
        <div className="font-semibold">Keep the new network settings? Undoing in {left} s</div>
        {newUrl && (
          <div className="mt-0.5">
            If this page stops responding, open{" "}
            <a className="font-semibold underline" href={newUrl}>
              the new address
            </a>{" "}
            to keep them.
          </div>
        )}
      </div>
      <button type="button" className="btn btn-sm" onClick={() => void keep()}>
        Keep settings
      </button>
    </div>
  );
}

const VIRTUAL_IFACE = /^(lo|br-|docker|veth|virbr|vnet|cni|flannel|kube|tap|tun\d|podman|lxc)/;

function isVirtual(name: string): boolean {
  return VIRTUAL_IFACE.test(name);
}

function isTailnet(name: string): boolean {
  return /^(tailscale|wg|zt)/.test(name) || name.startsWith("ZeroTier");
}

function v4(addrs: string[]): string | null {
  const a = addrs.find((x) => !x.includes(":"));
  return a ? a.split("/")[0]! : null;
}

function addrRows(iface: Iface): [string, string][] {
  const rows: [string, string][] = [];
  const strip = (a: string) => a.split("/")[0]!;
  const ipv4 = iface.addresses.filter((a) => !a.includes(":"));
  const ipv6 = iface.addresses.filter((a) => a.includes(":") && !a.toLowerCase().startsWith("fe80"));
  const link = iface.addresses.filter((a) => a.toLowerCase().startsWith("fe80"));
  ipv4.forEach((a) => rows.push(["IPv4", strip(a)]));
  ipv6.slice(0, 2).forEach((a) => rows.push(["IPv6", strip(a)]));
  link.slice(0, 1).forEach((a) => rows.push(["Link", strip(a)]));
  if (iface.mac) rows.push(["MAC", iface.mac]);
  return rows;
}

function TopoNode({ icon, name, addr, dark }: { icon: IconName; name: string; addr: string; dark?: boolean }) {
  return (
    <div className={`flex min-w-0 items-center gap-3 rounded-2xl px-3 py-2.5 ${dark ? "bg-panel text-white" : "border border-line-soft bg-surface"}`}>
      <span className={`flex size-10 flex-none items-center justify-center rounded-xl ${dark ? "bg-white text-[#171716]" : "bg-panel text-white"}`}>
        <Icon name={icon} size={18} />
      </span>
      <div className="min-w-0">
        <div className="truncate text-sm font-semibold">{name}</div>
        <div className={`truncate font-mono text-xs ${dark ? "text-white/60" : "text-muted"}`}>{addr}</div>
      </div>
    </div>
  );
}

function TopoLink() {
  return (
    <div className="relative hidden h-px min-w-6 flex-1 border-t border-dashed border-line md:block" aria-hidden="true">
      <span className="absolute left-1/2 top-1/2 size-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-ink" />
    </div>
  );
}

function IfaceCard({ iface, dark, canEdit, onEdit }: { iface: Iface; dark: boolean; canEdit: boolean; onEdit: () => void }) {
  const [down, downUnit] = splitRate(iface.rxBps);
  const [up, upUnit] = splitRate(iface.txBps);
  const chip = dark ? "bg-white/10 text-white/80" : "bg-subtle text-body";
  return (
    <section className={`flex min-w-0 flex-col gap-5 rounded-[28px] p-5 ${dark ? "bg-panel text-white" : "card"}`}>
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mr-1 font-mono text-lg font-semibold">{iface.name}</h2>
        {iface.primary && <span className={`chip ${chip}`}>Primary</span>}
        {isTailnet(iface.name) && <span className={`chip ${chip}`}>Remote access</span>}
        <span className={`chip ${chip}`}>{iface.config ? (iface.config.mode === "dhcp" ? "DHCP" : "Static") : "Not managed by Feather"}</span>
        {canEdit && (
          <button type="button" className={`btn btn-sm ml-auto ${dark ? "bg-white/10! text-white! hover:bg-white/20!" : "btn-secondary"}`} onClick={onEdit}>
            Configure
          </button>
        )}
      </div>
      <div className="flex flex-wrap gap-8">
        {([["arrowDown", "Download", down, downUnit], ["arrowUp", "Upload", up, upUnit]] as const).map(([ic, label, v, u]) => (
          <div key={label}>
            <div className={`flex items-center gap-1 text-xs ${dark ? "text-white/60" : "text-muted"}`}>
              <Icon name={ic} size={12} /> {label}
            </div>
            <p className="mt-1 flex items-baseline">
              <span className="font-display text-[34px] font-extrabold leading-none tabular-nums">{v}</span>
              <span className={`ml-1 text-sm font-medium ${dark ? "text-white/60" : "text-muted"}`}>{u}</span>
            </p>
          </div>
        ))}
      </div>
      <dl className={`flex flex-col gap-1.5 border-t border-dashed pt-4 font-mono text-xs ${dark ? "border-white/15" : "border-line"}`}>
        {addrRows(iface).map(([k, v], i) => (
          <div key={`${k}${i}`} className="flex min-w-0 gap-2">
            <dt className={dark ? "text-white/55" : "text-muted"}>{k} ·</dt>
            <dd className="truncate" title={v}>{v}</dd>
          </div>
        ))}
        {addrRows(iface).length === 0 && <div className={dark ? "text-white/55" : "text-muted"}>No address</div>}
      </dl>
    </section>
  );
}

function VirtualInterfaces({ list }: { list: Iface[] }) {
  const [all, setAll] = useState(false);
  if (list.length === 0) return null;
  const bridges = list.filter((i) => /^(br-|docker|virbr)/.test(i.name)).length;
  const veth = list.filter((i) => i.name.startsWith("veth")).length;
  const loop = list.some((i) => i.name === "lo");
  const summary = [bridges && `${bridges} ${bridges === 1 ? "bridge" : "bridges"}`, veth && `${veth} veth`, loop && "loopback"].filter(Boolean).join(" · ");
  const shown = all ? list : list.slice(0, 8);
  return (
    <section className="card flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="font-display text-base font-bold">Virtual interfaces</h2>
        <span className="text-xs text-muted">{summary}</span>
      </div>
      <div className="flex flex-wrap gap-2">
        {shown.map((i) => (
          <span key={i.name} className="rounded-full bg-subtle px-3.5 py-1.5 font-mono text-xs text-body">
            {i.name}
            {v4(i.addresses) && <span className="text-muted"> · {v4(i.addresses)}</span>}
          </span>
        ))}
        {list.length > 8 && (
          <button type="button" className="rounded-full bg-subtle px-3.5 py-1.5 text-xs font-semibold text-ink hover:bg-line-soft" onClick={() => setAll(!all)}>
            {all ? "Show less" : `+ ${list.length - 8} more`}
          </button>
        )}
      </div>
    </section>
  );
}

function InterfacesTab({ isAdmin }: { isAdmin: boolean }) {
  const [data, setData] = useState<NetworkOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<Iface | null>(null);
  const hostname = useTelemetry((s) => s.snapshot?.host.hostname);
  const load = useCallback(() => {
    api<NetworkOverview>("/network").then(setData, (e: unknown) => setError(errorMessage(e)));
  }, []);
  useEffect(() => {
    load();
    const id = window.setInterval(load, 5000);
    return () => window.clearInterval(id);
  }, [load]);

  const physical = data?.interfaces.filter((i) => !isVirtual(i.name)) ?? [];
  physical.sort((a, b) => Number(b.primary) - Number(a.primary));
  const virtual = data?.interfaces.filter((i) => isVirtual(i.name)) ?? [];
  const primary = physical.find((i) => i.primary) ?? physical[0];
  const tailnet = physical.find((i) => isTailnet(i.name));

  return (
    <div className="flex flex-col gap-5">
      <PendingBanner onDone={load} />
      {error && <Notice tone="error">{error}</Notice>}
      {data && !data.editable && (
        <Notice tone="info">
          {data.manager === "unknown" ? "This server's network is not managed by systemd-networkd" : `This server's network is managed by ${data.manager}`}, so it is shown read-only. Feather OS installs use systemd-networkd, which Feather can configure.
        </Notice>
      )}
      {data && (
        <section className="card flex animate-enter flex-col gap-5 xl:flex-row xl:items-center">
          <div className="flex min-w-0 flex-1 flex-col gap-2 md:flex-row md:items-center md:gap-0">
            {data.gateway && (
              <>
                <TopoNode icon="router" name="Router" addr={data.gateway} />
                <TopoLink />
              </>
            )}
            <TopoNode icon="feather" name={hostname ?? "This server"} addr={(primary && v4(primary.addresses)) ?? "No address"} dark />
            {tailnet && (
              <>
                <TopoLink />
                <TopoNode icon="grid" name={tailnet.name.startsWith("tailscale") ? "Tailnet" : /^(zt|ZeroTier)/.test(tailnet.name) ? "ZeroTier" : "WireGuard"} addr={v4(tailnet.addresses) ?? "Not connected"} />
              </>
            )}
          </div>
          <dl className="grid flex-none grid-cols-1 gap-4 sm:grid-cols-3 xl:w-[520px]">
            <div className="min-w-0">
              <dt className="text-xs text-muted">Default gateway</dt>
              <dd className="mt-1 truncate font-mono text-sm">{data.gateway ?? "—"}</dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs text-muted">DNS servers</dt>
              <dd className="mt-1 font-mono text-sm">
                {data.dns.length ? data.dns.slice(0, 3).map((d) => <div key={d} className="truncate" title={d}>{d}</div>) : "—"}
              </dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs text-muted">Managed by</dt>
              <dd className="mt-1 truncate font-mono text-sm">{data.manager}</dd>
            </div>
          </dl>
        </section>
      )}
      {physical.length > 0 && (
        <div className="grid animate-enter gap-5 [animation-delay:.08s] lg:grid-cols-2">
          {physical.map((iface) => (
            <IfaceCard key={iface.name} iface={iface} dark={iface === primary} canEdit={isAdmin && !!data?.editable} onEdit={() => setEditing(iface)} />
          ))}
        </div>
      )}
      <VirtualInterfaces list={virtual} />
      <InterfaceModal
        iface={editing}
        onClose={() => setEditing(null)}
        onApplied={(token, address) => {
          setEditing(null);
          try {
            sessionStorage.setItem(PENDING_KEY, JSON.stringify({ token, address, until: Date.now() + 120_000 }));
          } catch {
            // ignore
          }
          window.dispatchEvent(new Event("feather-network-pending"));
          load();
        }}
      />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Reverse proxy
// ---------------------------------------------------------------------------

const TLS_LABEL = { auto: "HTTPS (Let's Encrypt)", internal: "HTTPS (local certificate)", off: "HTTP only" } as const;

function RouteModal({ route, onClose, onSaved }: { route: ProxyRoute | null; onClose: () => void; onSaved: (warning?: string) => void }) {
  const stacks = useStacks((s) => s.stacks);
  const [draft, setDraft] = useState<ProxyRoute>({ id: 0, domain: "", upstream: "localhost:", tls: "auto", enabled: true });
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (route) setDraft(route);
    setError(null);
  }, [route]);
  const apps = stacks.map((s) => ({ name: stackTitle(s), port: stackWebPort(s) })).filter((a): a is { name: string; port: number } => a.port !== null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      const res = await api<{ warning?: string }>(draft.id ? `/network/proxy/${draft.id}` : "/network/proxy", { method: draft.id ? "PUT" : "POST", body: draft });
      onSaved(res.warning);
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <Modal
      open={route !== null}
      onClose={onClose}
      width={560}
      title={draft.id ? `Edit ${route?.domain}` : "New route"}
      subtitle="Point a domain at an app. Its DNS record must resolve to this server."
      footer={
        <button type="submit" form="route-form" className="btn">
          Save route
        </button>
      }
    >
      <form id="route-form" onSubmit={submit} className="flex flex-col gap-4">
        <label className="field">
          Domain
          <input required value={draft.domain} onChange={(e) => setDraft((d) => ({ ...d, domain: e.target.value }))} placeholder="photos.example.com" />
        </label>
        <label className="field">
          Send traffic to
          <input required value={draft.upstream} onChange={(e) => setDraft((d) => ({ ...d, upstream: e.target.value }))} placeholder="localhost:2283" />
        </label>
        {apps.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {apps.map((a) => (
              <button key={a.name} type="button" className="chip h-7! cursor-pointer bg-slate-soft text-body hover:bg-line" onClick={() => setDraft((d) => ({ ...d, upstream: `localhost:${a.port}` }))}>
                {a.name} · {a.port}
              </button>
            ))}
          </div>
        )}
        <label className="field">
          Security
          <select value={draft.tls} onChange={(e) => setDraft((d) => ({ ...d, tls: e.target.value as ProxyRoute["tls"] }))} className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-[15px]">
            <option value="auto">{TLS_LABEL.auto} — public domains</option>
            <option value="internal">{TLS_LABEL.internal} — home-network names</option>
            <option value="off">{TLS_LABEL.off}</option>
          </select>
        </label>
        {draft.tls === "auto" && <Notice tone="info">Let's Encrypt needs ports 80 and 443 forwarded to this server from your router.</Notice>}
        {error && <Notice tone="error">{error}</Notice>}
      </form>
    </Modal>
  );
}

function ProxyTab({ isAdmin, confirm }: { isAdmin: boolean; confirm: (c: ConfirmRequest) => void }) {
  const refreshStacks = useStacks((s) => s.refresh);
  const [data, setData] = useState<ProxyOverview | null>(null);
  const [editing, setEditing] = useState<ProxyRoute | null>(null);
  const [email, setEmail] = useState("");
  const [notice, setNotice] = useState<{ tone: "warn" | "error" | "ok"; text: string } | null>(null);
  const load = useCallback(() => {
    api<ProxyOverview>("/network/proxy").then((d) => {
      setData(d);
      setEmail(d.acmeEmail ?? "");
    }, (e: unknown) => setNotice({ tone: "error", text: errorMessage(e) }));
  }, []);
  useEffect(() => {
    load();
    void refreshStacks();
  }, [load, refreshStacks]);

  const after = (res: { warning?: string }) => {
    setNotice(res.warning ? { tone: "warn", text: res.warning } : null);
    load();
  };

  return (
    <div className="flex flex-col gap-4">
      {data && (
        <section className="card flex animate-enter flex-wrap items-center gap-4 [animation-delay:.1s]">
          <span className={`flex size-11 items-center justify-center rounded-[14px] ${data.caddyReachable ? "bg-green-soft text-green-ink" : "bg-amber-soft text-amber-ink"}`}>
            <Icon name="shield" size={22} />
          </span>
          <div className="min-w-[200px] flex-1">
            <div className="font-display text-base font-bold">Caddy {data.caddyVersion ?? ""}</div>
            <div className="text-xs text-muted">{data.caddyReachable ? "Serving your domains on ports 80 and 443" : "Not running — install or start caddy to publish routes"}</div>
          </div>
          {isAdmin && (
            <form
              className="flex flex-wrap items-end gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                api<{ warning?: string }>("/network/proxy/settings", { method: "PUT", body: { acmeEmail: email } }).then(
                  (r) => (after(r), setNotice({ tone: "ok", text: "Saved." })),
                  (err: unknown) => setNotice({ tone: "error", text: errorMessage(err) }),
                );
              }}
            >
              <label className="field">
                Certificate e-mail
                <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder="you@example.com" />
              </label>
              <button type="submit" className="btn btn-secondary">
                Save
              </button>
            </form>
          )}
        </section>
      )}
      {notice && <Notice tone={notice.tone}>{notice.text}</Notice>}

      <section className="card animate-enter p-2! [animation-delay:.14s]">
        <div className="flex items-center justify-between px-3 pt-3 pb-1">
          <h2 className="font-display text-base font-bold">Routes</h2>
          {isAdmin && (
            <button type="button" className="btn btn-sm" onClick={() => setEditing({ id: 0, domain: "", upstream: "localhost:", tls: "auto", enabled: true })}>
              <Icon name="plus" size={15} /> New route
            </button>
          )}
        </div>
        {data && data.routes.length === 0 ? (
          <div className="p-3">
            <EmptyState icon="network" title="No routes yet">
              Give apps a real address like photos.example.com, with HTTPS certificates handled for you.
            </EmptyState>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[680px] text-[13px]">
              <thead>
                <tr className="text-left text-xs text-muted">
                  <th className="px-3 py-2.5 font-medium">Domain</th>
                  <th className="px-3 py-2.5 font-medium">Target</th>
                  <th className="px-3 py-2.5 font-medium">Security</th>
                  <th className="px-3 py-2.5 font-medium">Enabled</th>
                  <th className="px-3 py-2.5" />
                </tr>
              </thead>
              <tbody>
                {data?.routes.map((r) => (
                  <tr key={r.id} className="border-t border-line-soft text-body">
                    <td className="px-3 py-3">
                      <a href={`${r.tls === "off" ? "http" : "https"}://${r.domain}`} target="_blank" rel="noopener" className="font-semibold">
                        {r.domain}
                      </a>
                    </td>
                    <td className="px-3 py-3 font-mono text-xs">{r.upstream}</td>
                    <td className="px-3 py-3">
                      <span className={`chip ${r.tls === "off" ? "bg-amber-soft text-amber-ink" : "bg-green-soft text-green-ink"}`}>{TLS_LABEL[r.tls]}</span>
                    </td>
                    <td className="px-3 py-3">
                      <button
                        type="button"
                        role="switch"
                        aria-checked={r.enabled}
                        aria-label={`${r.domain} enabled`}
                        disabled={!isAdmin}
                        onClick={() => api<{ warning?: string }>(`/network/proxy/${r.id}`, { method: "PUT", body: { ...r, enabled: !r.enabled } }).then(after, (e: unknown) => setNotice({ tone: "error", text: errorMessage(e) }))}
                        className={`flex h-6 w-10 rounded-full p-0.5 transition-colors ${r.enabled ? "justify-end bg-teal" : "bg-line"}`}
                      >
                        <span className="size-5 rounded-full bg-surface shadow" />
                      </button>
                    </td>
                    <td className="px-3 py-1.5">
                      {isAdmin && (
                        <div className="flex justify-end gap-0.5">
                          <button type="button" className="icon-btn size-9!" aria-label={`Edit ${r.domain}`} onClick={() => setEditing(r)}>
                            <Icon name="settings" size={17} />
                          </button>
                          <button
                            type="button"
                            className="icon-btn size-9! text-rose hover:bg-rose-soft!"
                            aria-label={`Delete ${r.domain}`}
                            onClick={() =>
                              confirm({
                                title: `Remove ${r.domain}?`,
                                body: "The domain stops reaching the app. The app itself keeps running.",
                                confirmLabel: "Remove",
                                danger: true,
                                run: () => api<{ warning?: string }>(`/network/proxy/${r.id}`, { method: "DELETE" }).then(after),
                              })
                            }
                          >
                            <Icon name="trash" size={17} />
                          </button>
                        </div>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
      <RouteModal
        route={editing}
        onClose={() => setEditing(null)}
        onSaved={(warning) => {
          setEditing(null);
          after({ warning });
        }}
      />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Remote access
// ---------------------------------------------------------------------------

function VpnTab({ isAdmin, confirm }: { isAdmin: boolean; confirm: (c: ConfirmRequest) => void }) {
  const [data, setData] = useState<VpnOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [authUrl, setAuthUrl] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [tunnel, setTunnel] = useState({ name: "wg0", config: "" });

  const load = useCallback(() => {
    api<VpnOverview>("/network/vpn").then(setData, (e: unknown) => setError(errorMessage(e)));
  }, []);
  useEffect(() => {
    load();
    const id = window.setInterval(load, 5000);
    return () => window.clearInterval(id);
  }, [load]);

  const tailscale = async (action: string) => {
    setBusy(true);
    setError(null);
    try {
      const res = await api<{ authUrl?: string | null }>("/network/tailscale", { body: { action } });
      setAuthUrl(res.authUrl ?? null);
      load();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const addTunnel = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      await api("/network/wireguard", { body: tunnel });
      setAdding(false);
      setTunnel({ name: "wg0", config: "" });
      load();
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const ts = data?.tailscale;
  const running = ts?.state === "Running";
  const link = authUrl ?? ts?.authUrl ?? null;

  return (
    <div className="flex flex-col gap-4">
      {error && <Notice tone="error">{error}</Notice>}
      <section className="card flex animate-enter flex-col gap-4 [animation-delay:.1s]">
        <div className="flex flex-wrap items-center gap-4">
          <span className={`flex size-11 items-center justify-center rounded-[14px] ${running ? "bg-green-soft text-green-ink" : "bg-slate-soft text-body"}`}>
            <Icon name="network" size={22} />
          </span>
          <div className="min-w-[200px] flex-1">
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Tailscale</h2>
              {ts?.installed && <span className={`chip ${running ? "bg-green-soft text-green-ink" : "bg-slate-soft text-body"}`}>{running ? "Connected" : ts.state ?? "Stopped"}</span>}
            </div>
            <div className="text-xs text-muted">
              {!ts?.installed
                ? "Private access to this server from anywhere. Install tailscale to use it."
                : running
                  ? `${ts.dnsName ?? ts.hostname ?? ""} · ${ts.ips.join(", ")}`
                  : "Reach Feather and your apps securely from your phone or laptop, without opening ports."}
            </div>
          </div>
          {isAdmin && ts?.installed && (
            <div className="flex flex-wrap gap-2">
              {running ? (
                <>
                  <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void tailscale("down")}>
                    Disconnect
                  </button>
                  <button type="button" className="btn btn-secondary btn-sm text-rose" disabled={busy} onClick={() => void tailscale("logout")}>
                    Sign out
                  </button>
                </>
              ) : (
                <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void tailscale("up")}>
                  {busy ? "Connecting…" : "Connect"}
                </button>
              )}
            </div>
          )}
        </div>
        {link && !running && (
          <Notice tone="info">
            Approve this server in your Tailscale account:{" "}
            <a href={link} target="_blank" rel="noopener" className="font-semibold underline">
              sign in to Tailscale
            </a>
            . This page updates once it connects.
          </Notice>
        )}
      </section>

      <section className="card animate-enter [animation-delay:.14s]">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="font-display text-base font-bold">WireGuard tunnels</h2>
            <p className="text-xs text-muted">{data?.wireguard.installed ? "Connect this server to a VPN provider or another network." : "Install wireguard-tools to use WireGuard."}</p>
          </div>
          {isAdmin && data?.wireguard.installed && (
            <button type="button" className="btn btn-sm" onClick={() => setAdding(true)}>
              <Icon name="plus" size={15} /> Add tunnel
            </button>
          )}
        </div>
        <ul className="mt-2">
          {data?.wireguard.tunnels.map((t) => (
            <li key={t.name} className="flex items-center gap-3 border-t border-line-soft py-3 first:border-t-0">
              <span className={`size-2 rounded-full ${t.active ? "bg-green" : "bg-muted/40"}`} />
              <span className="flex-1 font-mono text-sm font-semibold">{t.name}</span>
              <span className="text-xs text-muted">{t.active ? "Up" : "Down"}{t.enabled ? " · starts at boot" : ""}</span>
              {isAdmin && (
                <>
                  <button type="button" className="btn btn-secondary btn-sm" onClick={() => void api(`/network/wireguard/${t.name}/${t.active ? "down" : "up"}`, { method: "POST" }).then(load, (e: unknown) => setError(errorMessage(e)))}>
                    {t.active ? "Stop" : "Start"}
                  </button>
                  <button
                    type="button"
                    className="icon-btn size-9! text-rose hover:bg-rose-soft!"
                    aria-label={`Remove ${t.name}`}
                    onClick={() =>
                      confirm({
                        title: `Remove tunnel ${t.name}?`,
                        body: "The tunnel is stopped and its configuration deleted.",
                        confirmLabel: "Remove",
                        danger: true,
                        run: () => api(`/network/wireguard/${t.name}`, { method: "DELETE" }).then(load),
                      })
                    }
                  >
                    <Icon name="trash" size={17} />
                  </button>
                </>
              )}
            </li>
          ))}
          {data && data.wireguard.tunnels.length === 0 && <li className="py-4 text-center text-[13px] text-muted">No tunnels configured.</li>}
        </ul>
      </section>

      <Modal
        open={adding}
        onClose={() => setAdding(false)}
        width={620}
        title="Add WireGuard tunnel"
        subtitle="Paste the configuration file from your VPN provider or other server."
        footer={
          <button type="submit" form="wg-form" className="btn">
            Save tunnel
          </button>
        }
      >
        <form id="wg-form" onSubmit={addTunnel} className="flex flex-col gap-4">
          <label className="field max-w-xs">
            Name
            <input required pattern="[A-Za-z0-9_=+.\-]{1,15}" value={tunnel.name} onChange={(e) => setTunnel((t) => ({ ...t, name: e.target.value }))} />
          </label>
          <label className="field">
            Configuration
            <textarea required className="code-editor min-h-[220px]!" spellCheck={false} value={tunnel.config} onChange={(e) => setTunnel((t) => ({ ...t, config: e.target.value }))} placeholder={"[Interface]\nPrivateKey = …\nAddress = 10.0.0.2/32\n\n[Peer]\nPublicKey = …\nEndpoint = vpn.example.com:51820\nAllowedIPs = 10.0.0.0/24"} />
          </label>
          <p className="text-xs text-muted">Stored with owner-only permissions. Configurations that run commands (PostUp/PreDown) are refused.</p>
        </form>
      </Modal>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

export function Network() {
  const isAdmin = useAuth((s) => s.user?.role === "admin");
  const [tab, setTab] = useState<Tab>("interfaces");
  const [confirm, setConfirm] = useState<ConfirmRequest | null>(null);
  return (
    <>
      <section className="page-head">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="page-title">Network</h1>
            <HelpButton topic="network" showDirectory />
          </div>
          <p className="mt-1 text-sm text-muted">Addresses, domains for your apps and private remote access</p>
        </div>
        <div className="seg" role="tablist" aria-label="Network view">
          {(
            [
              ["interfaces", "Interfaces"],
              ["proxy", "Domains & HTTPS"],
              ["vpn", "Remote access"],
            ] as const
          ).map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>
              {label}
            </button>
          ))}
        </div>
      </section>
      {tab === "interfaces" && <InterfacesTab isAdmin={isAdmin} />}
      {tab === "proxy" && <ProxyTab isAdmin={isAdmin} confirm={setConfirm} />}
      {tab === "vpn" && <VpnTab isAdmin={isAdmin} confirm={setConfirm} />}
      <ConfirmDialog request={confirm} onClose={() => setConfirm(null)} />
    </>
  );
}

import { useEffect, useState, type FormEvent } from "react";
import { callBackend, type ClientStatePayload, type DiscoveredServer } from "./lib/bridge";
import { Icon, LogoTile, toast } from "./ui";

/** D3 — first-run sign-in: pick a discovered server (or type an address) and pair this PC. */
export function SignIn({ onPaired }: { onPaired: (s: ClientStatePayload) => void }) {
  const [servers, setServers] = useState<DiscoveredServer[]>([]);
  const [scanning, setScanning] = useState(false);
  const [choice, setChoice] = useState<string>("manual");
  const [address, setAddress] = useState("");
  const [remote, setRemote] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [totp, setTotp] = useState("");
  const [needTotp, setNeedTotp] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [remember, setRemember] = useState(true);

  // Remember me: fill in the last server, remote address and username.
  useEffect(() => {
    void callBackend<ClientStatePayload>("get_state")
      .then((st) => {
        const c = st.config;
        if (c.remember === false) {
          setRemember(false);
          return;
        }
        if (c.lanUrl) {
          setChoice("manual");
          setAddress(c.lanUrl);
        }
        if (c.vpnUrl) setRemote(c.vpnUrl);
        if (c.smb.username && c.tokenPrefix === null && c.lanUrl) setUsername(c.smb.username);
      })
      .catch(() => {});
  }, []);

  const scan = async () => {
    setScanning(true);
    try {
      const list = await callBackend<DiscoveredServer[]>("discover_servers");
      setServers(list);
      if (list.length > 0 && choice === "manual" && !address) setChoice(list[0]!.url);
    } finally {
      setScanning(false);
    }
  };

  useEffect(() => {
    void scan();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const serverUrl = choice === "manual" ? address.trim() : choice;
  const selected = servers.find((s) => s.url === choice);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const next = await callBackend<ClientStatePayload>("pair_server", {
        serverUrl,
        vpnUrl: remote.trim() || null,
        username,
        password,
        totpCode: totp.trim() || null,
        remember,
      });
      setPassword("");
      setTotp("");
      toast(true, `Connected to ${next.config.serverName}`);
      onPaired(next);
    } catch (err) {
      const msg = String(err);
      if (/totp|two-factor|2fa/i.test(msg)) {
        setNeedTotp(true);
        setError("Enter the 6-digit code from your authenticator app.");
      } else {
        setError(msg.replace(/^Error:\s*/, ""));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex h-screen items-stretch gap-3 bg-win p-3">
      <aside className="rise relative hidden w-[400px] flex-none flex-col justify-between overflow-hidden rounded-[20px] bg-panel p-9 text-white md:flex">
        <span className="pointer-events-none absolute -right-24 -bottom-24 size-72 rounded-full border border-white/10" />
        <span className="pointer-events-none absolute -right-8 -bottom-8 size-44 rounded-full border border-white/10" />
        <div className="flex items-center gap-3">
          <span className="flex size-11 items-center justify-center rounded-[14px] bg-white text-panel">
            <Icon name="feather" size={22} strokeWidth={2} />
          </span>
          <span className="text-[17px] font-semibold">Feather for Windows</span>
        </div>
        <div>
          <h1 className="text-[34px] leading-[1.1] font-semibold tracking-[-0.03em]">
            Your home server, right on your <span className="text-accent-on-ink">desktop.</span>
          </h1>
          <ul className="mt-7 flex flex-col gap-3.5 text-[14px] text-on-panel-muted">
            {[
              ["folder", "Main Storage in File Explorer"],
              ["history", "Back up this PC's folders"],
              ["peer", "PeerDrop files to your phone"],
            ].map(([icon, text]) => (
              <li key={text} className="flex items-center gap-3">
                <span className="flex size-8 items-center justify-center rounded-[10px] bg-panel-2 text-white">
                  <Icon name={icon as "folder"} size={16} />
                </span>
                {text}
              </li>
            ))}
          </ul>
        </div>
        <span className="text-[12px] text-on-panel-muted">Self-hosted · nothing goes through the cloud</span>
      </aside>

      <main className="rise flex flex-1 items-center justify-center overflow-auto rounded-[20px] bg-surface p-8" style={{ ["--i" as string]: 1 }}>
        <form onSubmit={submit} className="flex w-full max-w-[460px] flex-col gap-5">
          <div className="md:hidden">
            <LogoTile />
          </div>
          <div>
            <h2 className="text-[30px] font-semibold tracking-[-0.03em]">Connect to your server</h2>
            <p className="mt-1.5 text-[14px] text-muted">
              {scanning
                ? "Looking for Feather servers on your network…"
                : servers.length
                  ? `We found ${servers.length} Feather server${servers.length === 1 ? "" : "s"} on your network.`
                  : "No server found automatically. Enter its address below."}
            </p>
          </div>

          <div className="flex flex-col gap-2" role="radiogroup" aria-label="Server">
            {servers.map((s) => (
              <label
                key={s.url}
                className={`flex cursor-pointer items-center gap-3 rounded-[16px] bg-subtle px-4 py-3 ${choice === s.url ? "ring-[1.5px] ring-ink" : ""}`}
              >
                <input type="radio" name="server" className="sr-only" checked={choice === s.url} onChange={() => setChoice(s.url)} />
                <span className="flex size-10 items-center justify-center rounded-[12px] bg-panel text-white">
                  <Icon name="server" size={18} />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[15px] font-semibold">{s.name.replace(/^Feather OS on /, "")}</span>
                  <span className="block font-mono text-[12px] text-muted">{s.ip} · LAN</span>
                </span>
                <span className="chip chip-good">Online</span>
              </label>
            ))}
            <label className={`flex cursor-pointer flex-col gap-2.5 rounded-[16px] bg-subtle px-4 py-3 ${choice === "manual" ? "ring-[1.5px] ring-ink" : ""}`}>
              <span className="flex items-center gap-3">
                <input type="radio" name="server" className="sr-only" checked={choice === "manual"} onChange={() => setChoice("manual")} />
                <span className="flex size-10 items-center justify-center rounded-[12px] bg-soft text-body">
                  <Icon name="globe" size={18} />
                </span>
                <span className="flex-1 text-[15px] font-medium">Enter an address</span>
                <button type="button" className="btn btn-s" onClick={() => void scan()} disabled={scanning}>
                  <Icon name="refresh" size={14} /> {scanning ? "Scanning" : "Scan again"}
                </button>
              </span>
              {choice === "manual" && (
                <input className="input font-mono" placeholder="http://192.168.1.10:8080" value={address} onChange={(e) => setAddress(e.target.value)} autoFocus />
              )}
            </label>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <label className="field">
              Username
              <input className="input" autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} required />
            </label>
            <label className="field">
              Password
              <input className="input" type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
            </label>
          </div>
          {needTotp && (
            <label className="field">
              Two-factor code
              <input className="input font-mono tracking-[0.3em]" inputMode="numeric" maxLength={8} value={totp} onChange={(e) => setTotp(e.target.value.replace(/\D/g, ""))} autoFocus />
            </label>
          )}
          <details className="group rounded-[16px] bg-subtle px-4 py-3">
            <summary className="flex cursor-pointer list-none items-center justify-between text-[14px] font-medium">
              Away from home? Add a remote address
              <Icon name="plus" size={16} className="transition-transform group-open:rotate-45" />
            </summary>
            <p className="mt-2 text-[12.5px] text-muted">
              An HTTPS address that reaches your server from anywhere (for example a Tailscale Funnel or Cloudflare Tunnel link). Feather uses it automatically when the home network isn't available — no VPN needed on this PC.
            </p>
            <input className="input mt-2.5 font-mono" placeholder="https://feather.example.ts.net:8443" value={remote} onChange={(e) => setRemote(e.target.value)} />
          </details>

          {error && <div className="rounded-[14px] bg-bad-soft px-4 py-2.5 text-[13px] text-bad">{error}</div>}

          <label className="flex cursor-pointer items-center gap-3 rounded-[16px] px-1">
            <button type="button" role="switch" aria-checked={remember} aria-label="Remember me" className="switch" onClick={() => setRemember((r) => !r)} />
            <span className="min-w-0">
              <span className="block text-[14px] font-semibold">Remember me</span>
              <span className="block text-[12.5px] text-muted">{remember ? "Stay signed in on this PC and remember the server and username." : "Feather signs this PC out when you quit it."}</span>
            </span>
          </label>

          <div className="flex items-center gap-3">
            <button type="submit" className="btn btn-d h-[48px]! flex-1" disabled={busy || !serverUrl || !username || !password}>
              {busy ? "Connecting…" : "Sign in"}
            </button>
          </div>
          <p className="-mt-2 flex items-center gap-1.5 text-[12.5px] text-muted">
            <Icon name="lock" size={14} /> Your password is sent only to {selected?.name.replace(/^Feather OS on /, "") ?? "your server"}, once, to create this PC's own key.
          </p>
        </form>
      </main>
    </div>
  );
}

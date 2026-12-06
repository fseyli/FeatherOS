import { useEffect, useState, type FormEvent } from "react";
import { HelpButton } from "../../components/HelpGuide";
import { CodeInput, Modal, Notice } from "../../components/ui";
import { Switch } from "../../installer/InstallerShell";
import type { PowerCapabilities, PowerProfileConfig } from "../../installer/types";
import { api, errorMessage } from "../../lib/api";
import { bufToB64url, useAuth } from "../../store/auth";

// ---------------------------------------------------------------------------
// Users & Access (RBAC: admin / member / viewer)
// ---------------------------------------------------------------------------

interface UserRecord {
  id: number;
  username: string;
  displayName: string | null;
  role: "admin" | "member" | "viewer";
  totpEnabled: boolean;
  createdAt: number;
  lastLoginAt: number | null;
}

export function UsersPanel() {
  const me = useAuth((s) => s.user);
  const [users, setUsers] = useState<UserRecord[]>([]);
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [role, setRole] = useState<"admin" | "member" | "viewer">("member");
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const load = () => {
    void api<UserRecord[]>("/auth/users").then(setUsers, (e) => setMsg({ ok: false, text: errorMessage(e) }));
  };
  useEffect(load, []);

  async function create(e: FormEvent) {
    e.preventDefault();
    setMsg(null);
    try {
      await api("/auth/users", { body: { username, displayName, password, role } });
      setUsername("");
      setDisplayName("");
      setPassword("");
      setMsg({ ok: true, text: "Account created." });
      load();
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    }
  }

  async function setRoleFor(id: number, nextRole: string) {
    setMsg(null);
    try {
      await api(`/auth/users/${id}`, { method: "PATCH", body: { role: nextRole } });
      load();
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    }
  }

  async function remove(id: number) {
    setMsg(null);
    try {
      await api(`/auth/users/${id}`, { method: "DELETE" });
      load();
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    }
  }

  return (
    <div className="flex flex-col gap-5">
      <section className="card">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Users</h2>
              <HelpButton topic="users" size="sm" />
            </div>
            <p className="text-xs text-muted">{users.length} people can sign in to this server</p>
          </div>
        </div>
        {msg && (
          <div className="mt-3">
            <Notice tone={msg.ok ? "ok" : "error"}>{msg.text}</Notice>
          </div>
        )}
        <div className="mt-4 grid grid-cols-1 gap-3 md:grid-cols-2">
          {users.map((u) => {
            const initials = (u.displayName || u.username).slice(0, 2).toUpperCase();
            return (
              <div key={u.id} className="flex items-center gap-3 rounded-2xl border border-line-soft p-3">
                <span className="flex size-9 flex-none items-center justify-center rounded-full bg-teal text-xs font-bold text-white">
                  {initials}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-semibold">{u.displayName || u.username}</div>
                  <div className="text-xs text-muted">
                    @{u.username} · {u.totpEnabled ? "2FA on" : "No 2FA"}
                  </div>
                </div>
                <select
                  aria-label={`Role for ${u.username}`}
                  className="h-8 rounded-full border border-line bg-subtle px-2.5 text-xs font-semibold"
                  value={u.role}
                  disabled={u.id === me?.id}
                  onChange={(e) => void setRoleFor(u.id, e.target.value)}
                >
                  <option value="admin">Admin</option>
                  <option value="member">Member</option>
                  <option value="viewer">Viewer</option>
                </select>
                {u.id !== me?.id && (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm text-rose"
                    onClick={() => void remove(u.id)}
                  >
                    Remove
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </section>

      <section className="card">
        <h2 className="font-display text-base font-bold">Add user</h2>
        <p className="text-xs text-muted">Administrators manage the server; members use files/apps; viewers are read-only.</p>
        <form onSubmit={(e) => void create(e)} className="mt-4 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <label className="field">
            Username
            <input required minLength={2} value={username} onChange={(e) => setUsername(e.target.value)} placeholder="sam" />
          </label>
          <label className="field">
            Display name
            <input value={displayName} onChange={(e) => setDisplayName(e.target.value)} placeholder="Sam Morgan" />
          </label>
          <label className="field">
            Password
            <input type="password" required minLength={8} value={password} onChange={(e) => setPassword(e.target.value)} />
          </label>
          <label className="field">
            Role
            <select
              className="h-[46px] rounded-[14px] border border-line bg-surface px-3.5 text-sm"
              value={role}
              onChange={(e) => setRole(e.target.value as "admin" | "member" | "viewer")}
            >
              <option value="member">Member</option>
              <option value="viewer">Viewer (read-only)</option>
              <option value="admin">Administrator</option>
            </select>
          </label>
          <div className="sm:col-span-2">
            <button type="submit" className="btn btn-sm">Create user</button>
          </div>
        </form>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Security: 2FA (TOTP + Recovery Codes), Passkeys, Sessions, Scoped API Tokens
// ---------------------------------------------------------------------------

interface SessionInfo {
  id: string;
  createdAt: number;
  lastSeenAt: number;
  ip: string | null;
  userAgent: string | null;
  current: boolean;
}

interface ApiTokenInfo {
  id: number;
  name: string;
  prefix: string;
  scopes: string[];
  createdAt: number;
  lastUsedAt: number | null;
}

interface PasskeyInfo {
  id: string;
  name: string;
  createdAt: number;
  lastUsedAt: number | null;
}

const ALL_SCOPES = ["read", "apps", "storage", "files", "network", "admin"] as const;

export function SecurityPanel() {
  const user = useAuth((s) => s.user);
  const refreshMe = useAuth((s) => s.refreshMe);

  // TOTP
  const [setupData, setSetupData] = useState<{ secret: string; otpauthUri: string } | null>(null);
  const [totpCode, setTotpCode] = useState("");
  const [disablePw, setDisablePw] = useState("");
  const [disableCode, setDisableCode] = useState("");
  const [recoveryCodes, setRecoveryCodes] = useState<string[] | null>(null);
  const [totpMsg, setTotpMsg] = useState<{ ok: boolean; text: string } | null>(null);

  // Passkeys
  const [passkeys, setPasskeys] = useState<PasskeyInfo[]>([]);
  const [pkName, setPkName] = useState("");
  const [pkMsg, setPkMsg] = useState<{ ok: boolean; text: string } | null>(null);

  // Sessions & API tokens
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [tokens, setTokens] = useState<ApiTokenInfo[]>([]);
  const [tokName, setTokName] = useState("");
  const [tokScopes, setTokScopes] = useState<string[]>(["read"]);
  const [createdToken, setCreatedToken] = useState<string | null>(null);
  const [tokMsg, setTokMsg] = useState<string | null>(null);

  const loadAll = () => {
    void api<SessionInfo[]>("/auth/sessions").then(setSessions).catch(() => {});
    void api<ApiTokenInfo[]>("/auth/tokens").then(setTokens).catch(() => {});
    void api<PasskeyInfo[]>("/auth/passkeys").then(setPasskeys).catch(() => {});
  };
  useEffect(loadAll, []);

  async function startTotp() {
    setTotpMsg(null);
    const res = await api<{ secret: string; otpauthUri: string }>("/auth/totp/setup", { method: "POST" });
    setSetupData(res);
  }

  async function enableTotp(e: FormEvent) {
    e.preventDefault();
    setTotpMsg(null);
    try {
      const res = await api<{ enabled: boolean; recoveryCodes: string[] }>("/auth/totp/enable", {
        body: { code: totpCode },
      });
      setRecoveryCodes(res.recoveryCodes);
      setSetupData(null);
      setTotpCode("");
      await refreshMe();
      setTotpMsg({ ok: true, text: "Two-step sign in enabled. Save your recovery codes below." });
    } catch (err) {
      setTotpMsg({ ok: false, text: errorMessage(err) });
    }
  }

  async function disableTotp(e: FormEvent) {
    e.preventDefault();
    setTotpMsg(null);
    try {
      await api("/auth/totp/disable", { body: { password: disablePw, code: disableCode } });
      setDisablePw("");
      setDisableCode("");
      setRecoveryCodes(null);
      await refreshMe();
      setTotpMsg({ ok: true, text: "Two-step sign in disabled." });
    } catch (err) {
      setTotpMsg({ ok: false, text: errorMessage(err) });
    }
  }

  async function registerPasskey(e: FormEvent) {
    e.preventDefault();
    setPkMsg(null);
    if (!window.PublicKeyCredential) {
      setPkMsg({ ok: false, text: "WebAuthn passkeys require HTTPS or localhost in a supported browser." });
      return;
    }
    try {
      const opts = await api<{
        challenge: string;
        rp: { id: string; name: string };
        user: { id: string; name: string; displayName: string };
      }>("/auth/passkeys/register/start", { method: "POST" });

      const pad = "=".repeat((4 - (opts.challenge.length % 4)) % 4);
      const bin = atob((opts.challenge + pad).replace(/-/g, "+").replace(/_/g, "/"));
      const challengeBuf = Uint8Array.from(bin, (c) => c.charCodeAt(0));

      const cred = (await navigator.credentials.create({
        publicKey: {
          challenge: challengeBuf,
          rp: opts.rp,
          user: {
            id: new TextEncoder().encode(opts.user.id),
            name: opts.user.name,
            displayName: opts.user.displayName,
          },
          pubKeyCredParams: [{ type: "public-key", alg: -7 }],
          authenticatorSelection: { residentKey: "preferred", userVerification: "preferred" },
        },
      })) as PublicKeyCredential | null;

      if (!cred) throw new Error("Passkey registration cancelled.");
      const resp = cred.response as AuthenticatorAttestationResponse;
      const spki = resp.getPublicKey?.();
      if (!spki) throw new Error("Browser did not expose SPKI public key.");

      await api("/auth/passkeys/register/finish", {
        body: {
          name: pkName.trim() || "Passkey",
          credentialId: bufToB64url(cred.rawId),
          publicKeySpki: bufToB64url(spki),
          clientDataJson: bufToB64url(resp.clientDataJSON),
        },
      });
      setPkName("");
      setPkMsg({ ok: true, text: "Passkey registered." });
      loadAll();
    } catch (err) {
      setPkMsg({ ok: false, text: errorMessage(err) });
    }
  }

  async function createToken(e: FormEvent) {
    e.preventDefault();
    setTokMsg(null);
    setCreatedToken(null);
    try {
      const res = await api<{ token: string }>("/auth/tokens", {
        body: { name: tokName, scopes: tokScopes, expiresDays: 90 },
      });
      setCreatedToken(res.token);
      setTokName("");
      loadAll();
    } catch (err) {
      setTokMsg(errorMessage(err));
    }
  }

  return (
    <div className="flex flex-col gap-5">
      {/* Two-step verification (TOTP) */}
      <section className="card">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Two-step sign in (TOTP)</h2>
              <HelpButton topic="security" size="sm" />
            </div>
            <p className="text-xs text-muted">Use any authenticator app (1Password, Bitwarden, Google Authenticator).</p>
          </div>
          <span className={`chip ${user?.totpEnabled ? "bg-green-soft text-green-ink" : "bg-slate-soft text-body"}`}>
            {user?.totpEnabled ? "Enabled" : "Off"}
          </span>
        </div>

        {totpMsg && (
          <div className="mt-3">
            <Notice tone={totpMsg.ok ? "ok" : "error"}>{totpMsg.text}</Notice>
          </div>
        )}

        {recoveryCodes && (
          <div className="mt-4 rounded-2xl border border-amber/30 bg-amber-soft p-4">
            <div className="text-xs font-bold text-amber-ink">One-time recovery codes (shown once)</div>
            <div className="mt-2 grid grid-cols-2 gap-1.5 font-mono text-xs font-semibold text-ink sm:grid-cols-4">
              {recoveryCodes.map((c) => (
                <div key={c} className="rounded-lg bg-surface px-2.5 py-1.5 text-center">{c}</div>
              ))}
            </div>
          </div>
        )}

        {!user?.totpEnabled && !setupData && (
          <button type="button" className="btn btn-sm mt-4" onClick={() => void startTotp()}>
            Set up two-step sign in
          </button>
        )}

        {setupData && (
          <form onSubmit={(e) => void enableTotp(e)} className="mt-4 flex flex-col gap-3 rounded-2xl bg-subtle p-4">
            <div className="text-xs font-semibold">1. Add this secret key to your authenticator app</div>
            <div className="flex flex-wrap items-center gap-2">
              <code className="rounded-xl bg-surface px-3 py-2 font-mono text-xs font-bold">{setupData.secret}</code>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void navigator.clipboard.writeText(setupData.otpauthUri)}
              >
                Copy otpauth URI
              </button>
            </div>
            <div className="flex max-w-sm flex-col gap-2">
              <span className="text-[13px] font-medium text-body">2. Enter the 6-digit code to verify</span>
              <CodeInput label="6-digit verification code" value={totpCode} onChange={setTotpCode} />
            </div>
            <div className="flex gap-2">
              <button type="submit" className="btn btn-sm">Verify and enable</button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => setSetupData(null)}>Cancel</button>
            </div>
          </form>
        )}

        {user?.totpEnabled && (
          <form onSubmit={(e) => void disableTotp(e)} className="mt-4 grid max-w-xl grid-cols-1 gap-3 sm:grid-cols-2">
            <label className="field">
              Current password
              <input type="password" required value={disablePw} onChange={(e) => setDisablePw(e.target.value)} />
            </label>
            <label className="field">
              6-digit or recovery code
              <input required className="font-mono" value={disableCode} onChange={(e) => setDisableCode(e.target.value)} />
            </label>
            <div className="sm:col-span-2">
              <button type="submit" className="btn btn-secondary btn-sm text-rose">Disable 2FA</button>
            </div>
          </form>
        )}
      </section>

      {/* Passkeys */}
      <section className="card">
        <h2 className="font-display text-base font-bold">Passkeys (WebAuthn)</h2>
        <p className="text-xs text-muted">Sign in with Touch ID, Windows Hello, or a hardware security key.</p>
        {pkMsg && (
          <div className="mt-3">
            <Notice tone={pkMsg.ok ? "ok" : "error"}>{pkMsg.text}</Notice>
          </div>
        )}
        <form onSubmit={(e) => void registerPasskey(e)} className="mt-4 flex flex-wrap items-end gap-2.5">
          <label className="field min-w-[220px] flex-1">
            Device label
            <input value={pkName} onChange={(e) => setPkName(e.target.value)} placeholder="MacBook Touch ID" />
          </label>
          <button type="submit" className="btn btn-sm h-[46px]!">Add passkey</button>
        </form>
        {passkeys.length > 0 && (
          <div className="mt-4 divide-y divide-line-soft">
            {passkeys.map((pk) => (
              <div key={pk.id} className="flex items-center justify-between py-2.5 text-sm">
                <div>
                  <div className="font-semibold">{pk.name}</div>
                  <div className="text-xs text-muted">
                    Added {new Date(pk.createdAt * 1000).toLocaleDateString()}
                  </div>
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose"
                  onClick={() => void api(`/auth/passkeys/${pk.id}`, { method: "DELETE" }).then(loadAll)}
                >
                  Remove
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Active Sessions */}
      <section className="card">
        <h2 className="font-display text-base font-bold">Active sessions</h2>
        <p className="text-xs text-muted">Revoke any browser or device immediately.</p>
        <div className="mt-3 divide-y divide-line-soft">
          {sessions.map((s) => (
            <div key={s.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 font-semibold">
                  <span>{s.ip ?? "Unknown IP"}</span>
                  {s.current && <span className="chip bg-teal-soft text-teal">This session</span>}
                </div>
                <div className="truncate text-xs text-muted">
                  {s.userAgent || "API / Browser"} · last active {new Date(s.lastSeenAt * 1000).toLocaleString()}
                </div>
              </div>
              {!s.current && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose"
                  onClick={() => void api(`/auth/sessions/${s.id}`, { method: "DELETE" }).then(loadAll)}
                >
                  Revoke
                </button>
              )}
            </div>
          ))}
        </div>
      </section>

      {/* Scoped API Tokens */}
      <section className="card">
        <h2 className="font-display text-base font-bold">Scoped API tokens</h2>
        <p className="text-xs text-muted">For the Feather CLI, automation scripts, and future companion apps.</p>
        {tokMsg && <div className="mt-3"><Notice tone="error">{tokMsg}</Notice></div>}
        {createdToken && (
          <div className="mt-3 rounded-2xl border border-green/30 bg-green-soft p-3.5 text-xs">
            <div className="font-semibold text-green-ink">Token created — copy it now, it will not be shown again:</div>
            <div className="mt-1.5 flex items-center gap-2">
              <code className="flex-1 break-all rounded-lg bg-surface px-2.5 py-1.5 font-mono text-ink">{createdToken}</code>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void navigator.clipboard.writeText(createdToken)}
              >
                Copy
              </button>
            </div>
          </div>
        )}
        <form onSubmit={(e) => void createToken(e)} className="mt-4 flex flex-col gap-3">
          <div className="flex flex-wrap items-end gap-3">
            <label className="field min-w-[220px] flex-1">
              Token name
              <input required value={tokName} onChange={(e) => setTokName(e.target.value)} placeholder="Backup script" />
            </label>
            <button type="submit" className="btn btn-sm h-[46px]!">Create token</button>
          </div>
          <div className="flex flex-wrap gap-2">
            {ALL_SCOPES.map((sc) => {
              const on = tokScopes.includes(sc);
              return (
                <button
                  key={sc}
                  type="button"
                  onClick={() =>
                    setTokScopes(on ? tokScopes.filter((x) => x !== sc) : [...tokScopes, sc])
                  }
                  className={`chip h-7 px-3 ${on ? "bg-ink text-white" : "bg-slate-soft text-body"}`}
                >
                  {sc}
                </button>
              );
            })}
          </div>
        </form>
        {tokens.length > 0 && (
          <div className="mt-4 divide-y divide-line-soft">
            {tokens.map((t) => (
              <div key={t.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5 text-sm">
                <div>
                  <div className="font-semibold">
                    {t.name} <span className="font-mono text-xs text-muted">({t.prefix}…)</span>
                  </div>
                  <div className="text-xs text-muted">Scopes: {t.scopes.join(", ")}</div>
                </div>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose"
                  onClick={() => void api(`/auth/tokens/${t.id}`, { method: "DELETE" }).then(loadAll)}
                >
                  Revoke
                </button>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Firewall (nftables default-deny + confirm-or-revert) & Exposure Monitor
// ---------------------------------------------------------------------------

interface FirewallRule {
  id: number;
  port: number;
  proto: "tcp" | "udp";
  source: string;
  action: "accept" | "drop";
  comment: string;
  enabled: boolean;
}

interface FirewallResponse {
  config: {
    enabled: boolean;
    defaultInbound: "drop" | "accept";
    allowSsh: boolean;
    allowSharesLan: boolean;
    allowVpn: boolean;
    rules: FirewallRule[];
  };
  previewNft: string;
  pendingRevertAt: number | null;
  applyWarning: string | null;
}

interface ExposureResponse {
  available: boolean;
  firewallEnabled: boolean;
  note: string | null;
  entries: {
    proto: string;
    bindAddr: string;
    port: number;
    process: string | null;
    status: string;
    note: string;
  }[];
}

export function FirewallExposurePanel() {
  const [fw, setFw] = useState<FirewallResponse | null>(null);
  const [exp, setExp] = useState<ExposureResponse | null>(null);
  const [port, setPort] = useState("8096");
  const [proto, setProto] = useState<"tcp" | "udp">("tcp");
  const [source, setSource] = useState("lan");
  const [comment, setComment] = useState("");
  const [msg, setMsg] = useState<string | null>(null);

  const load = () => {
    void api<FirewallResponse>("/security/firewall").then(setFw, (e) => setMsg(errorMessage(e)));
    void api<ExposureResponse>("/security/exposure").then(setExp).catch(() => {});
  };
  useEffect(load, []);

  async function save(nextCfg: FirewallResponse["config"]) {
    setMsg(null);
    try {
      const res = await api<FirewallResponse>("/security/firewall", { method: "PUT", body: nextCfg });
      setFw(res);
      void api<ExposureResponse>("/security/exposure").then(setExp).catch(() => {});
    } catch (err) {
      setMsg(errorMessage(err));
    }
  }

  async function confirm() {
    await api("/security/firewall/confirm", { method: "POST" });
    load();
  }

  function addRule(e: FormEvent) {
    e.preventDefault();
    if (!fw) return;
    const p = Number(port);
    if (!Number.isInteger(p) || p < 1 || p > 65535) {
      setMsg("Port must be between 1 and 65535.");
      return;
    }
    const next = {
      ...fw.config,
      rules: [
        ...fw.config.rules,
        { id: Date.now(), port: p, proto, source, action: "accept" as const, comment, enabled: true },
      ],
    };
    setComment("");
    void save(next);
  }

  return (
    <div className="flex flex-col gap-5">
      {fw?.pendingRevertAt && (
        <section className="card border-amber/30 bg-amber-soft">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="text-sm font-semibold text-amber-ink">
              Firewall change applied — confirm within 2 minutes or Feather rolls it back automatically.
            </div>
            <button type="button" className="btn btn-sm" onClick={() => void confirm()}>
              Keep firewall rules
            </button>
          </div>
        </section>
      )}

      {fw?.applyWarning && <Notice tone="warn">{fw.applyWarning}</Notice>}
      {msg && <Notice tone="error">{msg}</Notice>}

      {fw && (
        <section className="card">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <h2 className="font-display text-base font-bold">Firewall (nftables)</h2>
                <HelpButton topic="firewall" size="sm" />
              </div>
              <p className="text-xs text-muted">Default-deny inbound protection. Ports 8080/8443 are always preserved.</p>
            </div>
            <Switch
              checked={fw.config.enabled}
              onChange={(v) => void save({ ...fw.config, enabled: v })}
              label="Enable firewall"
            />
          </div>

          <div className="mt-4 divide-y divide-line-soft">
            <div className="flex items-center justify-between py-2.5 text-sm">
              <div>
                <div className="font-semibold">Allow SSH (port 22)</div>
                <div className="text-xs text-muted">Remote terminal login</div>
              </div>
              <Switch
                checked={fw.config.allowSsh}
                onChange={(v) => void save({ ...fw.config, allowSsh: v })}
                label="Allow SSH"
              />
            </div>
            <div className="flex items-center justify-between py-2.5 text-sm">
              <div>
                <div className="font-semibold">Allow SMB / NFS shares on LAN</div>
                <div className="text-xs text-muted">Private networks only (RFC 1918 + Tailscale)</div>
              </div>
              <Switch
                checked={fw.config.allowSharesLan}
                onChange={(v) => void save({ ...fw.config, allowSharesLan: v })}
                label="Allow shares"
              />
            </div>
            <div className="flex items-center justify-between py-2.5 text-sm">
              <div>
                <div className="font-semibold">Allow Tailscale & WireGuard</div>
                <div className="text-xs text-muted">Encrypted mesh and VPN tunnels</div>
              </div>
              <Switch
                checked={fw.config.allowVpn}
                onChange={(v) => void save({ ...fw.config, allowVpn: v })}
                label="Allow VPN"
              />
            </div>
          </div>

          <form onSubmit={addRule} className="mt-4 grid grid-cols-2 gap-2.5 sm:grid-cols-5">
            <input
              className="h-10 rounded-xl border border-line px-3 font-mono text-sm"
              value={port}
              onChange={(e) => setPort(e.target.value)}
              placeholder="Port"
            />
            <select
              className="h-10 rounded-xl border border-line bg-surface px-3 text-sm"
              value={proto}
              onChange={(e) => setProto(e.target.value as "tcp" | "udp")}
            >
              <option value="tcp">TCP</option>
              <option value="udp">UDP</option>
            </select>
            <input
              className="h-10 rounded-xl border border-line px-3 font-mono text-sm"
              value={source}
              onChange={(e) => setSource(e.target.value)}
              placeholder="lan / any / CIDR"
            />
            <input
              className="h-10 rounded-xl border border-line px-3 text-sm"
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              placeholder="App label"
            />
            <button type="submit" className="btn btn-sm h-10!">Allow port</button>
          </form>

          {fw.config.rules.length > 0 && (
            <div className="mt-3 divide-y divide-line-soft">
              {fw.config.rules.map((r, idx) => (
                <div key={idx} className="flex items-center justify-between py-2 text-xs">
                  <span className="font-mono font-semibold">
                    {r.proto.toUpperCase()} {r.port} · from {r.source} {r.comment ? `· ${r.comment}` : ""}
                  </span>
                  <button
                    type="button"
                    className="text-rose hover:underline"
                    onClick={() =>
                      void save({ ...fw.config, rules: fw.config.rules.filter((_, i) => i !== idx) })
                    }
                  >
                    Remove
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>
      )}

      {/* Exposure Monitor */}
      <section className="card">
        <div className="flex items-center justify-between">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="font-display text-base font-bold">Service exposure monitor</h2>
              <HelpButton topic="firewall" size="sm" />
            </div>
            <p className="text-xs text-muted">Live listening sockets compared against your firewall.</p>
          </div>
          <button type="button" className="btn btn-secondary btn-sm" onClick={load}>Refresh</button>
        </div>
        {exp && !exp.available && (
          <p className="mt-3 text-xs text-muted">{exp.note ?? "Exposure inspection unavailable on this platform."}</p>
        )}
        {exp && exp.available && (
          <div className="mt-3 divide-y divide-line-soft text-xs">
            {exp.entries.map((e, i) => (
              <div key={i} className="flex flex-wrap items-center justify-between gap-2 py-2">
                <div className="font-mono font-semibold">
                  {e.proto.toUpperCase()} {e.bindAddr}:{e.port} {e.process ? `(${e.process})` : ""}
                </div>
                <div className="flex items-center gap-2">
                  <span className="text-muted">{e.note}</span>
                  <span
                    className={`chip ${
                      e.status === "exposed"
                        ? "bg-amber-soft text-amber-ink"
                        : e.status === "protected" || e.status === "local"
                          ? "bg-green-soft text-green-ink"
                          : "bg-blue-soft text-blue"
                    }`}
                  >
                    {e.status.replace("_", " ")}
                  </span>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Power & Device Profile Panel (Settings › Power & hardware)
// ---------------------------------------------------------------------------

export function PowerProfilePanel() {
  const [cap, setCap] = useState<PowerCapabilities | null>(null);
  const [cfg, setCfg] = useState<PowerProfileConfig | null>(null);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    void api<{ capabilities: PowerCapabilities; config: PowerProfileConfig }>("/system/power/profile").then(
      (res) => {
        setCap(res.capabilities);
        setCfg(res.config);
      },
      (e) => setMsg({ ok: false, text: errorMessage(e) }),
    );
  }, []);

  async function save(next: PowerProfileConfig) {
    setCfg(next);
    setMsg(null);
    try {
      const res = await api<{ ok: boolean; warning: string | null }>("/system/power/profile", {
        method: "PUT",
        body: next,
      });
      setMsg({ ok: !res.warning, text: res.warning ?? "Power profile saved and applied." });
    } catch (err) {
      setMsg({ ok: false, text: errorMessage(err) });
    }
  }

  if (!cfg || !cap) {
    return <section className="card text-sm text-muted">Probing power & hardware capabilities…</section>;
  }

  return (
    <section className="card">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Power & device profile</h2>
            <HelpButton topic="power" size="sm" />
          </div>
          <p className="text-xs text-muted">{cap.deviceLabel}</p>
        </div>
        {cap.hasBattery && (
          <span className="chip bg-green-soft text-green-ink">Battery {cap.batteryPercent ?? "?"}%</span>
        )}
      </div>
      {msg && <div className="mt-3"><Notice tone={msg.ok ? "ok" : "warn"}>{msg.text}</Notice></div>}
      <div className="mt-3 divide-y divide-line-soft">
        <div className="flex items-center justify-between py-2.5 text-sm">
          <div>
            <div className="font-semibold">Keep running with lid closed</div>
            <div className="text-xs text-muted">Turns built-in screen off while keeping services online</div>
          </div>
          <Switch
            checked={cfg.lidClosedKeepRunning}
            onChange={(v) => void save({ ...cfg, lidClosedKeepRunning: v })}
            label="Lid closed"
          />
        </div>
        <div className="flex items-center justify-between py-2.5 text-sm">
          <div>
            <div className="font-semibold">Never sleep or hibernate</div>
            <div className="text-xs text-muted">Masks sleep targets and ignores short power-button taps</div>
          </div>
          <Switch checked={cfg.neverSleep} onChange={(v) => void save({ ...cfg, neverSleep: v })} label="Never sleep" />
        </div>
        <div className="flex items-center justify-between py-2.5 text-sm">
          <div>
            <div className="font-semibold">Hardware watchdog & panic reboot</div>
            <div className="text-xs text-muted">{cap.watchdogDevice ?? "systemd RuntimeWatchdogSec=60s"}</div>
          </div>
          <Switch
            checked={cfg.watchdogEnabled}
            onChange={(v) => void save({ ...cfg, watchdogEnabled: v })}
            label="Watchdog"
          />
        </div>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------------------
// Audit Log Panel
// ---------------------------------------------------------------------------

interface AuditItem {
  id: number;
  ts: number;
  username: string | null;
  action: string;
  detail: string | null;
  ip: string | null;
}

export function AuditLogPanel() {
  const [items, setItems] = useState<AuditItem[]>([]);
  useEffect(() => {
    void api<AuditItem[]>("/security/audit?limit=80").then(setItems).catch(() => {});
  }, []);

  return (
    <section className="card">
      <div className="flex items-center gap-2">
        <h2 className="font-display text-base font-bold">Security audit log</h2>
        <HelpButton topic="audit" size="sm" />
      </div>
      <p className="text-xs text-muted">Recent sign-ins, account changes, firewall edits, and system actions.</p>
      <div className="mt-3 divide-y divide-line-soft text-xs">
        {items.map((it) => (
          <div key={it.id} className="flex flex-wrap items-center justify-between gap-2 py-2">
            <div>
              <span className="font-mono font-semibold text-ink">{it.action}</span>
              {it.detail && <span className="ml-2 text-muted">{it.detail}</span>}
            </div>
            <div className="text-muted">
              {it.username ?? "system"} · {it.ip ?? "local"} · {new Date(it.ts * 1000).toLocaleString()}
            </div>
          </div>
        ))}
      </div>
    </section>
  );
}

interface CompanionDeviceItem {
  id: number;
  deviceName: string;
  platform: string;
  tokenPrefix: string;
  lastSeenAt: number | null;
  lastIp: string | null;
  createdAt: number;
}

export function CompanionDevicesCard() {
  const [devices, setDevices] = useState<CompanionDeviceItem[]>([]);
  const load = () => {
    void api<CompanionDeviceItem[]>("/auth/device-tokens").then(setDevices).catch(() => {});
  };
  useEffect(load, []);

  return (
    <section className="card">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex items-center gap-2">
            <h2 className="font-display text-base font-bold">Paired companion devices</h2>
            <HelpButton topic="security" size="sm" />
          </div>
          <p className="text-xs text-muted">
            Windows tray and Android companion apps paired via <code className="font-mono">_feather._tcp</code> mDNS or VPN.
          </p>
        </div>
        <span className="chip bg-slate-soft text-body">{devices.length} paired</span>
      </div>
      {devices.length === 0 ? (
        <p className="mt-3 text-xs text-muted">No companion clients paired yet.</p>
      ) : (
        <div className="mt-3 divide-y divide-line-soft text-xs">
          {devices.map((d) => (
            <div key={d.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5">
              <div>
                <span className="text-sm font-semibold text-ink">{d.deviceName}</span>
                <span className="ml-2 chip bg-teal-soft text-teal capitalize">{d.platform}</span>
                <div className="mt-0.5 text-muted">
                  Token <code className="font-mono">{d.tokenPrefix}…</code> · IP {d.lastIp ?? "—"} · Last seen{" "}
                  {d.lastSeenAt ? new Date(d.lastSeenAt * 1000).toLocaleString() : "—"}
                </div>
              </div>
              <div className="flex gap-2">
                <LostButton id={d.id} name={d.deviceName} onDone={load} />
                <button
                  type="button"
                  className="btn btn-secondary btn-sm text-rose!"
                  onClick={async () => {
                    await api(`/auth/device-token/${d.id}`, { method: "DELETE" });
                    load();
                  }}
                >
                  Revoke
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

interface LostReport {
  deviceName: string;
  lastSeenAt: number | null;
  lastIp: string | null;
  route: "home" | "internet" | null;
  lastBackupAt: number | null;
  lostAt: number | null;
  wipedAt: number | null;
}

/** "This device is lost": locks it out, wipes Feather's data on it when it next connects. */
function LostButton({ id, name, onDone }: { id: number; name: string; onDone: () => void }) {
  const [report, setReport] = useState<LostReport | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const when = (t: number | null) => (t ? new Date(t * 1000).toLocaleString() : "never");
  const open = async () => {
    setError(null);
    try {
      setReport(await api<LostReport>(`/auth/device-token/${id}/report`));
      setConfirm(true);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const markLost = async () => {
    try {
      setReport(await api<LostReport>(`/auth/device-token/${id}/lost`, { method: "POST" }));
      onDone();
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  return (
    <>
      <button type="button" className="btn btn-secondary btn-sm" onClick={() => void open()}>
        Lost?
      </button>
      <Modal
        open={confirm}
        onClose={() => setConfirm(false)}
        width={460}
        title={report?.lostAt ? `${name} is marked lost` : `Is ${name} lost?`}
        footer={
          report?.lostAt ? (
            <button type="button" className="btn btn-sm" onClick={() => setConfirm(false)}>Close</button>
          ) : (
            <>
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => setConfirm(false)}>Cancel</button>
              <button type="button" className="btn btn-sm bg-rose! text-white!" onClick={() => void markLost()}>Mark as lost</button>
            </>
          )
        }
      >
        {report && (
          <div className="flex flex-col gap-3 text-[14px]">
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5">
              <dt className="text-muted">Last seen</dt>
              <dd>{when(report.lastSeenAt)}</dd>
              <dt className="text-muted">From</dt>
              <dd>{report.lastIp ? `${report.lastIp} (${report.route === "home" ? "your home network" : "the internet"})` : "unknown"}</dd>
              <dt className="text-muted">Last photo backup</dt>
              <dd>{when(report.lastBackupAt)}</dd>
            </dl>
            {report.lostAt ? (
              <p className="rounded-xl bg-subtle px-3.5 py-2.5">
                {report.wipedAt
                  ? `It connected on ${when(report.wipedAt)} and cleared Feather's data from itself.`
                  : "It can't reach your server any more. The next time it connects, it clears Feather's data (downloaded music, cached photos, its sign-in) and signs out."}
              </p>
            ) : (
              <p className="text-body">
                Marking it lost stops it reaching your server straight away. The next time it connects, it clears Feather's own data from itself. The rest of the phone isn't touched.
              </p>
            )}
          </div>
        )}
        {error && <p className="mt-3 text-[13px] text-rose">{error}</p>}
      </Modal>
    </>
  );
}

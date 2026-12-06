import { motion } from "framer-motion";
import { useEffect, useState, type FormEvent } from "react";
import { PhoneApprovalCard } from "../components/ApprovalPrompt";
import { waitForApproval, type Approval, type ApprovalStatus } from "../lib/approval";
import { FeatherMark, Icon } from "../components/icons";
import { ApiError, errorMessage } from "../lib/api";
import { useAuth } from "../store/auth";
import { CodeInput } from "../components/ui";

/** Sign-in (password + TOTP/recovery code + optional WebAuthn passkey), or first-run setup. */
export function Login({ mode }: { mode: "login" | "setup" }) {
  const login = useAuth((s) => s.login);
  const loginWithPasskey = useAuth((s) => s.loginWithPasskey);
  const setup = useAuth((s) => s.setup);
  const passkeysAvailable = useAuth((s) => s.passkeysAvailable);

  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [mfaStep, setMfaStep] = useState(false);
  const [useRecovery, setUseRecovery] = useState(false);
  const [mfaCode, setMfaCode] = useState("");
  const [busy, setBusy] = useState(false);
  // "Approve on your phone": the request we're waiting on, and its live status.
  const [phone, setPhone] = useState<{ approval: Approval; mfaAvailable: boolean } | null>(null);
  const [phoneStatus, setPhoneStatus] = useState<ApprovalStatus | "waiting">("waiting");

  useEffect(() => {
    if (!phone) return;
    setPhoneStatus("waiting");
    const ctl = new AbortController();
    void waitForApproval(phone.approval, ctl.signal).then(async (status) => {
      if (ctl.signal.aborted) return;
      setPhoneStatus(status);
      if (status !== "approved") return;
      try {
        await login(username.trim(), password, { approvalId: phone.approval.id, approvalNonce: phone.approval.nonce });
      } catch (err) {
        setError(errorMessage(err));
        setPhone(null);
      }
    });
    return () => ctl.abort();
  }, [phone, login, username, password]);
  const [error, setError] = useState<string | null>(null);
  const isSetup = mode === "setup";

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError(null);
    if (isSetup && password !== confirm) {
      setError("The passwords do not match.");
      return;
    }
    setBusy(true);
    try {
      if (isSetup) {
        await setup(username.trim(), password);
      } else {
        const extra = mfaStep
          ? useRecovery
            ? { recoveryCode: mfaCode.trim() }
            : { totpCode: mfaCode.trim() }
          : undefined;
        const outcome = await login(username.trim(), password, extra);
        if (outcome.kind === "mfa_required") {
          setMfaStep(true);
          setMfaCode("");
        } else if (outcome.kind === "phone") {
          setPhone({ approval: outcome.approval, mfaAvailable: outcome.mfaAvailable });
        }
      }
    } catch (err) {
      if (err instanceof ApiError && err.status === 429 && err.retryAfter) {
        const minutes = Math.ceil(err.retryAfter / 60);
        setError(`Too many attempts. Try again in ${minutes} minute${minutes === 1 ? "" : "s"}.`);
      } else {
        setError(errorMessage(err));
      }
      if (!mfaStep) {
        setPassword("");
        setConfirm("");
      } else {
        setMfaCode("");
      }
    } finally {
      setBusy(false);
    }
  };

  const handlePasskey = async () => {
    setError(null);
    setBusy(true);
    try {
      await loginWithPasskey();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="flex min-h-screen flex-col items-center justify-center gap-7 px-4 py-10">
      <div className="pill flex h-11 animate-enter items-center gap-2.5 px-4 text-[13px] font-medium">
        <span className="live-dot" />
        {location.hostname} is online
      </div>

      <motion.div
        initial={{ opacity: 0, y: 18 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.7, ease: [0.2, 0.8, 0.2, 1], delay: 0.08 }}
        className="flex w-full max-w-[980px] flex-wrap overflow-hidden rounded-[30px] border border-line bg-surface shadow-[0_30px_60px_-36px_rgb(22_24_29/0.35)]"
      >
        <section
          aria-hidden="true"
          className="relative hidden min-h-[540px] flex-[1_1_400px] flex-col justify-between overflow-hidden bg-ink p-9 text-white md:flex"
        >
          <svg viewBox="0 0 400 400" className="absolute -top-16 -right-32 size-[520px] opacity-50">
            <g className="origin-center animate-[spin_40s_linear_infinite]">
              <circle cx="200" cy="200" r="150" fill="none" stroke="#2E3138" strokeDasharray="2 10" />
              <circle cx="350" cy="200" r="6" fill="#8FD3C8" />
            </g>
            <g className="origin-center animate-[spin_60s_linear_infinite_reverse]">
              <circle cx="200" cy="200" r="100" fill="none" stroke="#2E3138" strokeDasharray="2 8" />
              <circle cx="200" cy="100" r="4" fill="#A9C0F5" />
            </g>
            <circle cx="200" cy="200" r="190" fill="none" stroke="#23262C" />
          </svg>
          <div className="relative flex items-center gap-2.5">
            <span className="font-display text-lg font-extrabold">Feather OS</span>
          </div>
          <div className="relative">
            <motion.span
              animate={{ y: [0, -8, 0], rotate: [0, -4, 0] }}
              transition={{ duration: 5, repeat: Infinity, ease: "easeInOut" }}
              className="flex size-[84px] items-center justify-center rounded-[28px] bg-surface"
            >
              <FeatherMark size={48} tone="onLight" />
            </motion.span>
            <h2 className="mt-6 font-display text-[34px] leading-tight font-extrabold">
              Your files, apps
              <br />
              and memories.
              <br />
              <span className="text-[#8FD3C8]">At home.</span>
            </h2>
          </div>
          <p className="relative text-[13px] text-[#9EA2AA]">Self-hosted on Debian. Open source.</p>
        </section>

        <section className="flex flex-[1_1_380px] flex-col justify-center gap-6 px-10 py-11">
          <div>
            <h1 className="font-display text-[28px] font-extrabold">
              {isSetup ? "Create your account" : mfaStep || phone ? "Two-step verification" : "Sign in"}
            </h1>
            <p className="mt-1.5 text-sm text-muted">
              {isSetup
                ? "This first account becomes the server administrator."
                : mfaStep
                  ? `Enter the code for ${username}`
                  : `Welcome back to ${location.hostname}`}
            </p>
          </div>

          {phone && !mfaStep ? (
            <div className="flex flex-col gap-4">
              <PhoneApprovalCard approval={phone.approval} status={phoneStatus} />
              {(phoneStatus === "denied" || phoneStatus === "expired") && (
                <button type="button" className="btn w-full" onClick={() => setPhone(null)}>
                  Try again
                </button>
              )}
              <div className="flex items-center justify-between text-xs">
                <button
                  type="button"
                  className="font-semibold text-teal"
                  onClick={() => {
                    setMfaStep(true);
                    setUseRecovery(!phone.mfaAvailable);
                    setMfaCode("");
                  }}
                >
                  {phone.mfaAvailable ? "Use an authenticator code instead" : "Use a recovery code instead"}
                </button>
                <button type="button" className="text-muted hover:text-ink" onClick={() => setPhone(null)}>
                  Back
                </button>
              </div>
            </div>
          ) : (
          <form onSubmit={submit} className="flex flex-col gap-4" noValidate={false}>
            {!mfaStep ? (
              <>
                <label className="field">
                  Username
                  <input
                    type="text"
                    autoComplete="username"
                    autoCapitalize="none"
                    spellCheck={false}
                    required
                    minLength={2}
                    maxLength={32}
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                  />
                </label>
                <label className="field">
                  Password
                  <input
                    type="password"
                    autoComplete={isSetup ? "new-password" : "current-password"}
                    required
                    minLength={8}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                  />
                </label>
                {isSetup && (
                  <label className="field">
                    Confirm password
                    <input
                      type="password"
                      autoComplete="new-password"
                      required
                      minLength={8}
                      value={confirm}
                      onChange={(e) => setConfirm(e.target.value)}
                    />
                  </label>
                )}
              </>
            ) : (
              <>
                {useRecovery ? (
                  <label className="field">
                    Recovery code (XXXX-XXXX-XXXX)
                    <input
                      type="text"
                      autoComplete="one-time-code"
                      required
                      autoFocus
                      className="font-mono tracking-widest"
                      placeholder="ABCD-EFGH-JKLM"
                      value={mfaCode}
                      onChange={(e) => setMfaCode(e.target.value)}
                    />
                  </label>
                ) : (
                  <div className="flex flex-col gap-2">
                    <span className="text-[13px] font-medium text-body">6-digit authenticator code</span>
                    <CodeInput label="6-digit authenticator code" value={mfaCode} onChange={setMfaCode} autoFocus />
                  </div>
                )}
                <div className="flex items-center justify-between text-xs">
                  <button
                    type="button"
                    className="font-semibold text-teal"
                    onClick={() => {
                      setUseRecovery((r) => !r);
                      setMfaCode("");
                    }}
                  >
                    {useRecovery ? "Use authenticator app code" : "Use a one-time recovery code"}
                  </button>
                  <button
                    type="button"
                    className="text-muted hover:text-ink"
                    onClick={() => {
                      setMfaStep(false);
                      setMfaCode("");
                      setError(null);
                    }}
                  >
                    Back
                  </button>
                </div>
              </>
            )}

            {error && (
              <p role="alert" className="rounded-xl bg-rose-soft px-3.5 py-2.5 text-[13px] font-medium text-rose">
                {error}
              </p>
            )}

            <button type="submit" className="btn mt-1 w-full" disabled={busy} aria-busy={busy}>
              {busy
                ? isSetup
                  ? "Creating…"
                  : "Signing in…"
                : isSetup
                  ? "Create administrator"
                  : mfaStep
                    ? "Verify and sign in"
                    : "Sign in"}
            </button>

            {!isSetup && !mfaStep && passkeysAvailable && typeof window !== "undefined" && "PublicKeyCredential" in window && (
              <button
                type="button"
                className="btn btn-secondary w-full"
                disabled={busy}
                onClick={() => void handlePasskey()}
              >
                <Icon name="lock" size={16} />
                Sign in with passkey
              </button>
            )}
          </form>
          )}
        </section>
      </motion.div>
    </main>
  );
}

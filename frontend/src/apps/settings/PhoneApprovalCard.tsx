import { useEffect, useState } from "react";
import { Icon } from "../../components/icons";
import { api, errorMessage } from "../../lib/api";

interface Settings {
  mode: "off" | "login" | "login+admin";
  phones: { id: number; name: string }[];
  recoveryCodesLeft: number;
  totpEnabled: boolean;
}

const OPTIONS: { value: Settings["mode"]; label: string; hint: string }[] = [
  { value: "off", label: "Off", hint: "Sign in with your password (and 2FA code, if it's on)." },
  { value: "login", label: "Sign-ins", hint: "Each sign-in on the web waits for a tap on your phone." },
  { value: "login+admin", label: "Sign-ins and admin actions", hint: "Also restarts, firewall changes, deleting shares, removing devices and turning off 2FA." },
];

/** Settings → Account & 2FA: "Approve on your phone". */
export function PhoneApprovalCard() {
  const [s, setS] = useState<Settings | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);

  useEffect(() => {
    void api<Settings>("/auth/phone-approval").then(setS).catch((e) => setError(errorMessage(e)));
  }, []);

  const choose = async (mode: Settings["mode"]) => {
    if (!s || mode === s.mode) return;
    setBusy(true);
    setError(null);
    try {
      const r = await api<{ mode: Settings["mode"]; recoveryCodes: string[] | null }>("/auth/phone-approval", { method: "PUT", body: { mode } });
      setS({ ...s, mode: r.mode, recoveryCodesLeft: r.recoveryCodes ? r.recoveryCodes.length : s.recoveryCodesLeft });
      if (r.recoveryCodes) setCodes(r.recoveryCodes);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="card">
      <div className="flex items-start gap-4">
        <span className="flex size-11 flex-none items-center justify-center rounded-[15px] bg-ink text-white">
          <Icon name="phone" size={20} />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="text-[17px] font-semibold">Approve on your phone</h2>
          <p className="mt-0.5 text-[13.5px] text-muted">
            Instead of typing a code, approve on your phone by picking the number shown on the screen. Your 2FA app and recovery codes still work if you lose your phone.
          </p>
        </div>
      </div>

      {s && s.phones.length === 0 && (
        <p className="mt-4 rounded-xl bg-subtle px-3.5 py-2.5 text-[13px] text-body">
          Sign in to the Feather app on your Android phone first, then come back here.
        </p>
      )}

      {s && (
        <div className="mt-4 flex flex-col gap-2" role="radiogroup" aria-label="Approve on your phone">
          {OPTIONS.map((o) => (
            <button
              key={o.value}
              type="button"
              role="radio"
              aria-checked={s.mode === o.value}
              disabled={busy || (o.value !== "off" && s.phones.length === 0)}
              onClick={() => void choose(o.value)}
              className={`flex items-start gap-3 rounded-[16px] border px-4 py-3 text-left transition-colors disabled:opacity-50 ${
                s.mode === o.value ? "border-ink bg-ink text-white" : "border-line hover:bg-subtle"
              }`}
            >
              <span className={`mt-1 size-3.5 flex-none rounded-full border-2 ${s.mode === o.value ? "border-white bg-white" : "border-line"}`} />
              <span>
                <span className="block text-[14px] font-semibold">{o.label}</span>
                <span className={`block text-[12.5px] ${s.mode === o.value ? "text-white/75" : "text-muted"}`}>{o.hint}</span>
              </span>
            </button>
          ))}
          {s.phones.length > 0 && (
            <p className="text-[12.5px] text-muted">
              Phones that can approve: {[...new Set(s.phones.map((p) => p.name))].join(", ")} · Open the Feather app when you sign in; it asks straight away.
            </p>
          )}
        </div>
      )}

      {codes && (
        <div className="mt-4 rounded-[16px] bg-amber-soft px-4 py-3.5 text-amber-ink">
          <p className="text-[13.5px] font-semibold">Save these recovery codes now</p>
          <p className="mt-0.5 text-[12.5px]">Each one signs you in once if you don't have your phone. They won't be shown again.</p>
          <div className="mt-2 grid grid-cols-2 gap-1.5 font-mono text-[13px]">
            {codes.map((c) => (
              <span key={c}>{c}</span>
            ))}
          </div>
        </div>
      )}

      {error && <p className="mt-3 text-[13px] font-medium text-rose">{error}</p>}
    </section>
  );
}

import { create } from "zustand";
import { api } from "../lib/api";
import type { Approval } from "../lib/approval";
import type { AuthStatus, User } from "../lib/types";

type Phase = "loading" | "setup" | "login" | "ready" | "offline";

export type LoginOutcome =
  | { kind: "authenticated" }
  | { kind: "mfa_required" }
  | { kind: "phone"; approval: Approval; mfaAvailable: boolean };

interface AuthState {
  phase: Phase;
  user: User | null;
  passkeysAvailable: boolean;
  init: () => Promise<void>;
  login: (
    username: string,
    password: string,
    extra?: { totpCode?: string; recoveryCode?: string; approvalId?: number; approvalNonce?: string },
  ) => Promise<LoginOutcome>;
  loginWithPasskey: () => Promise<void>;
  setup: (username: string, password: string) => Promise<void>;
  logout: () => Promise<void>;
  changePassword: (currentPassword: string, newPassword: string) => Promise<void>;
  refreshMe: () => Promise<void>;
  expire: () => void;
}

function b64urlToBuf(s: string): ArrayBuffer {
  const pad = "=".repeat((4 - (s.length % 4)) % 4);
  const b64 = (s + pad).replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(b64);
  const arr = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
  return arr.buffer;
}

export function bufToB64url(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export const useAuth = create<AuthState>((set) => ({
  phase: "loading",
  user: null,
  passkeysAvailable: false,

  init: async () => {
    try {
      const status = await api<AuthStatus>("/auth/status");
      const pk = Boolean(status.passkeysAvailable);
      if (status.setupRequired) set({ phase: "setup", user: null, passkeysAvailable: pk });
      else if (status.user) set({ phase: "ready", user: status.user, passkeysAvailable: pk });
      else set({ phase: "login", user: null, passkeysAvailable: pk });
    } catch {
      set({ phase: "offline", user: null });
    }
  },

  login: async (username, password, extra) => {
    const res = await api<User | { mfaRequired: true } | { approvalRequired: true; approval: Approval; mfaAvailable: boolean }>(
      "/auth/login",
      { body: { username, password, ...extra } },
    );
    if ("approvalRequired" in res && res.approvalRequired) {
      return { kind: "phone", approval: res.approval, mfaAvailable: res.mfaAvailable };
    }
    if ("mfaRequired" in res && res.mfaRequired) {
      return { kind: "mfa_required" };
    }
    set({ phase: "ready", user: res as User });
    return { kind: "authenticated" };
  },

  loginWithPasskey: async () => {
    if (!window.PublicKeyCredential) {
      throw new Error("Passkeys are not supported in this browser or context (HTTPS/localhost required).");
    }
    const start = await api<{
      challenge: string;
      rpId: string;
      allowCredentials: { type: "public-key"; id: string }[];
    }>("/auth/passkeys/login/start", { method: "POST" });

    const cred = (await navigator.credentials.get({
      publicKey: {
        challenge: b64urlToBuf(start.challenge),
        rpId: start.rpId,
        userVerification: "preferred",
        allowCredentials: start.allowCredentials.map((c) => ({
          type: "public-key",
          id: b64urlToBuf(c.id),
        })),
      },
    })) as PublicKeyCredential | null;

    if (!cred) throw new Error("Passkey sign-in was cancelled.");
    const resp = cred.response as AuthenticatorAssertionResponse;
    const user = await api<User>("/auth/passkeys/login/finish", {
      body: {
        credentialId: bufToB64url(cred.rawId),
        authenticatorData: bufToB64url(resp.authenticatorData),
        clientDataJson: bufToB64url(resp.clientDataJSON),
        signature: bufToB64url(resp.signature),
      },
    });
    set({ phase: "ready", user });
  },

  setup: async (username, password) => {
    const user = await api<User>("/auth/setup", { body: { username, password } });
    set({ phase: "ready", user });
  },

  logout: async () => {
    try {
      await api("/auth/logout", { method: "POST" });
    } finally {
      set({ phase: "login", user: null });
    }
  },

  changePassword: async (currentPassword, newPassword) => {
    const user = await api<User>("/auth/password", { body: { currentPassword, newPassword } });
    set({ user });
  },

  refreshMe: async () => {
    const user = await api<User>("/auth/me");
    set({ user });
  },

  expire: () => set({ phase: "login", user: null }),
}));

import { create } from "zustand";

/** A request waiting on the user's phone (see backend api/approvals.rs). */
export interface Approval {
  id: number;
  nonce: string;
  code: number;
  expiresAt: number;
  summary: string;
}

export type ApprovalStatus = "pending" | "approved" | "denied" | "expired";

/** Polls until the phone answers or the request runs out. */
export async function waitForApproval(a: Approval, signal?: AbortSignal): Promise<ApprovalStatus> {
  while (!signal?.aborted) {
    try {
      const r = await fetch(`/api/auth/approvals/${a.id}?nonce=${encodeURIComponent(a.nonce)}`, { credentials: "same-origin" });
      if (r.ok) {
        const { status } = (await r.json()) as { status: ApprovalStatus };
        if (status !== "pending") return status;
      }
    } catch {
      // Network blip: keep waiting until the request expires.
    }
    if (Date.now() / 1000 > a.expiresAt + 2) return "expired";
    await new Promise((res) => setTimeout(res, 1500));
  }
  return "expired";
}

interface PromptState {
  current: Approval | null;
  resolve: ((ok: boolean) => void) | null;
  ask: (a: Approval) => Promise<boolean>;
  close: (ok: boolean) => void;
}

/** One approval prompt at a time for admin actions (ApprovalPrompt renders it). */
export const useApprovalPrompt = create<PromptState>((set, get) => ({
  current: null,
  resolve: null,
  ask: (a) =>
    new Promise<boolean>((resolve) => {
      get().resolve?.(false);
      set({ current: a, resolve });
    }),
  close: (ok) => {
    get().resolve?.(ok);
    set({ current: null, resolve: null });
  },
}));

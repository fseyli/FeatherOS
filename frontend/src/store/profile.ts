import { create } from "zustand";
import { api, ApiError } from "../lib/api";

/** The signed-in account's profile picture version (0 = none). */
interface ProfileState {
  avatarVersion: number;
  /** Which account the version belongs to. */
  loadedFor: number | null;
  load: (userId: number) => Promise<void>;
  upload: (file: File) => Promise<void>;
  remove: () => Promise<void>;
}

export const useProfile = create<ProfileState>((set) => ({
  avatarVersion: 0,
  loadedFor: null,
  load: async (userId) => {
    set({ loadedFor: userId, avatarVersion: 0 });
    const p = await api<{ avatarVersion: number }>("/auth/profile").catch(() => null);
    set({ avatarVersion: p?.avatarVersion ?? 0 });
  },
  upload: async (file) => {
    const r = await fetch("/api/auth/avatar", { method: "PUT", credentials: "same-origin", headers: { "Content-Type": file.type || "application/octet-stream" }, body: file });
    const body = (await r.json().catch(() => ({}))) as { avatarVersion?: number; error?: string };
    if (!r.ok) throw new ApiError(r.status, body.error ?? "Could not save the picture");
    set({ avatarVersion: body.avatarVersion ?? 0 });
  },
  remove: async () => {
    await api("/auth/avatar", { method: "DELETE" });
    set({ avatarVersion: 0 });
  },
}));

export const avatarUrl = (userId: number, version: number) => `/api/auth/avatar/${userId}?v=${version}`;

import { create } from "zustand";
import { api } from "../lib/api";
import type { DockerInfo, Stack } from "../lib/types";

interface StacksState {
  stacks: Stack[];
  docker: DockerInfo | null;
  loaded: boolean;
  error: string | null;
  refresh: () => Promise<void>;
}

let inflight: Promise<void> | null = null;

/** Installed apps (compose stacks) and Docker availability, shared by pages. */
export const useStacks = create<StacksState>((set) => ({
  stacks: [],
  docker: null,
  loaded: false,
  error: null,
  refresh: () => {
    inflight ??= Promise.all([api<Stack[]>("/stacks"), api<DockerInfo>("/docker/info")])
      .then(([stacks, docker]) => set({ stacks, docker, loaded: true, error: null }))
      .catch((err: unknown) => set({ loaded: true, error: err instanceof Error ? err.message : "Cannot load apps" }))
      .finally(() => {
        inflight = null;
      });
    return inflight;
  },
}));

/** Web address of a stack's UI, from its metadata or its first published port. */
export function stackWebPort(stack: Stack): number | null {
  if (stack.app.port) return stack.app.port;
  const main = stack.containers.find((c) => c.service === stack.app.mainService) ?? stack.containers[0];
  return main?.ports.find((p) => p.public && p.protocol === "tcp")?.public ?? null;
}

export function stackTitle(stack: Stack): string {
  return stack.app.title ?? stack.name.replace(/[-_]/g, " ").replace(/\b\w/g, (c) => c.toUpperCase());
}

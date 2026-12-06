import { create } from "zustand";
import { api, ApiError } from "../lib/api";
import type { Snapshot } from "../lib/types";
import { useAuth } from "./auth";

/** Samples kept for charts (about 3 minutes at the default 1.5 s interval). */
export const HISTORY_LENGTH = 120;

type Connection = "idle" | "connecting" | "live" | "reconnecting";

export interface History {
  ts: number[];
  cpu: number[];
  memory: number[];
  rx: number[];
  tx: number[];
}

interface TelemetryState {
  connection: Connection;
  snapshot: Snapshot | null;
  history: History;
  connect: () => void;
  disconnect: () => void;
}

const emptyHistory = (): History => ({ ts: [], cpu: [], memory: [], rx: [], tx: [] });

function push(list: number[], value: number): number[] {
  const next = list.length >= HISTORY_LENGTH ? list.slice(list.length - HISTORY_LENGTH + 1) : list.slice();
  next.push(value);
  return next;
}

let socket: WebSocket | null = null;
let retryTimer: number | undefined;
let attempts = 0;
let wanted = false;

export const useTelemetry = create<TelemetryState>((set, get) => {
  const ingest = (snap: Snapshot) => {
    const { history } = get();
    const memoryPercent = snap.memory.total > 0 ? (snap.memory.used / snap.memory.total) * 100 : 0;
    set({
      snapshot: snap,
      connection: "live",
      history: {
        ts: push(history.ts, snap.ts),
        cpu: push(history.cpu, snap.cpu.usage),
        memory: push(history.memory, memoryPercent),
        rx: push(history.rx, snap.network.rxBps),
        tx: push(history.tx, snap.network.txBps),
      },
    });
  };

  const scheduleReconnect = () => {
    if (!wanted) return;
    set({ connection: "reconnecting" });
    const delay = Math.min(1000 * 2 ** attempts, 15000);
    attempts += 1;
    retryTimer = window.setTimeout(open, delay);
  };

  const open = () => {
    if (!wanted) return;
    const protocol = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${protocol}://${location.host}/api/telemetry/ws`);
    socket = ws;

    ws.onopen = () => {
      attempts = 0;
    };
    ws.onmessage = (event) => {
      try {
        ingest(JSON.parse(event.data as string) as Snapshot);
      } catch {
        // Ignore malformed frames; the next sample replaces it.
      }
    };
    ws.onclose = () => {
      if (socket !== ws) return;
      socket = null;
      // The upgrade is refused with 401 when the session expired; confirm
      // before retrying so the user lands on the sign-in screen.
      api("/auth/me")
        .then(scheduleReconnect)
        .catch((err: unknown) => {
          if (err instanceof ApiError && err.status === 401) {
            wanted = false;
            set({ connection: "idle" });
            useAuth.getState().expire();
          } else {
            scheduleReconnect();
          }
        });
    };
  };

  return {
    connection: "idle",
    snapshot: null,
    history: emptyHistory(),

    connect: () => {
      if (wanted) return;
      wanted = true;
      attempts = 0;
      set({ connection: "connecting" });
      // Paint immediately from the REST snapshot while the socket opens.
      api<Snapshot>("/telemetry/snapshot")
        .then((snap) => {
          if (wanted && !get().snapshot) ingest(snap);
        })
        .catch(() => undefined);
      open();
    },

    disconnect: () => {
      wanted = false;
      window.clearTimeout(retryTimer);
      const ws = socket;
      socket = null;
      ws?.close();
      set({ connection: "idle", snapshot: null, history: emptyHistory() });
    },
  };
});

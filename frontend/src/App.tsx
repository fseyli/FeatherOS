import { HandoffBanner } from "./components/Handoff";
import { LegacyAccess } from "./apps/LegacyAccess";
import { ApprovalPrompt } from "./components/ApprovalPrompt";
import { AnimatePresence, MotionConfig, motion } from "framer-motion";
import { lazy, Suspense, useEffect, type ComponentType, type JSX } from "react";
import { Login } from "./apps/Login";
import { Overview } from "./apps/Overview";
import { FloatingNav } from "./components/desktop/FloatingNav";
import { FeatherMark } from "./components/icons";
import { ToastViewport } from "./components/Toast";
import { PAGE_ENTER } from "./lib/motion";
import { useRoute, type Route } from "./lib/router";
import { PlayerBar } from "./apps/music/PlayerBar";
import { useAuth } from "./store/auth";
import { useTelemetry } from "./store/telemetry";

function lazyScreen(loader: () => Promise<{ default: ComponentType }>): () => JSX.Element {
  const Lazy = lazy(loader);
  return function LazyRoute() {
    return (
      <Suspense fallback={<div className="mt-24 flex justify-center"><span className="live-dot" /></div>}>
        <Lazy />
      </Suspense>
    );
  };
}

const Files = lazyScreen(() => import("./apps/Files").then((m) => ({ default: m.Files })));
const Gallery = lazyScreen(() => import("./apps/Gallery").then((m) => ({ default: m.Gallery })));
const Movies = lazyScreen(() => import("./apps/Movies").then((m) => ({ default: m.Movies })));
const Music = lazyScreen(() => import("./apps/Music").then((m) => ({ default: m.Music })));
const AppStore = lazyScreen(() => import("./apps/AppStore").then((m) => ({ default: m.AppStore })));
const Containers = lazyScreen(() => import("./apps/Containers").then((m) => ({ default: m.Containers })));
const Storage = lazyScreen(() => import("./apps/Storage").then((m) => ({ default: m.Storage })));
const Backup = lazyScreen(() => import("./apps/Backup").then((m) => ({ default: m.Backup })));
const Virtualization = lazyScreen(() => import("./apps/Virtualization").then((m) => ({ default: m.Virtualization })));
const Network = lazyScreen(() => import("./apps/Network").then((m) => ({ default: m.Network })));
const Monitor = lazyScreen(() => import("./apps/Monitor").then((m) => ({ default: m.Monitor })));
const Terminal = lazyScreen(() => import("./apps/Terminal").then((m) => ({ default: m.Terminal })));
const Settings = lazyScreen(() => import("./apps/Settings").then((m) => ({ default: m.Settings })));

const SCREENS: Record<Route, () => JSX.Element> = {
  overview: Overview,
  files: Files,
  gallery: Gallery,
  movies: Movies,
  music: Music,
  apps: AppStore,
  containers: Containers,
  storage: Storage,
  backup: Backup,
  vms: Virtualization,
  network: Network,
  terminal: Terminal,
  monitor: Monitor,
  settings: Settings,
};

function Splash({ offline }: { offline?: boolean }) {
  const init = useAuth((s) => s.init);
  return (
    <main className="flex min-h-screen flex-col items-center justify-center gap-5 px-4 text-center">
      <span className="flex size-16 items-center justify-center rounded-[22px] bg-ink">
        <FeatherMark size={36} />
      </span>
      {offline ? (
        <>
          <p className="text-sm text-muted">The Feather daemon is not responding.</p>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => void init()}>
            Try again
          </button>
        </>
      ) : (
        <span className="live-dot" aria-label="Loading" />
      )}
    </main>
  );
}

function Desktop() {
  const route = useRoute();
  const connect = useTelemetry((s) => s.connect);
  const disconnect = useTelemetry((s) => s.disconnect);

  useEffect(() => {
    connect();
    return disconnect;
  }, [connect, disconnect]);

  useEffect(() => {
    const titles: Record<Route, string> = {
      overview: "Overview",
      files: "Feather Files",
      gallery: "Feather Gallery",
      movies: "Feather Movies",
      music: "Feather Music",
      apps: "App Store",
      containers: "Containers",
      storage: "Storage",
      backup: "Feather BackUp",
      vms: "Virtualization",
      network: "Network",
      terminal: "Terminal",
      monitor: "Monitor",
      settings: "Settings",
    };
    document.title = `${titles[route]} · Feather OS`;
    window.scrollTo({ top: 0 });
  }, [route]);

  const Screen = SCREENS[route];
  return (
    <div className="mx-auto max-w-[1480px] px-4 pt-5 pb-16 sm:px-7">
      <FloatingNav route={route} />
      <AnimatePresence mode="wait">
        <motion.main
          key={route}
          {...PAGE_ENTER}
        >
          <Screen />
        </motion.main>
      </AnimatePresence>
      <ToastViewport />
      <PlayerBar />
      <HandoffBanner />
    </div>
  );
}

export function App() {
  const phase = useAuth((s) => s.phase);
  const init = useAuth((s) => s.init);

  useEffect(() => {
    void init();
  }, [init]);

  const view = (() => {
    switch (phase) {
      case "loading":
        return <Splash />;
      case "offline":
        return <Splash offline />;
      case "setup":
        return <Login mode="setup" />;
      case "login":
        return location.hash.startsWith("#/legacy") ? <LegacyAccess /> : <Login mode="login" />;
      case "ready":
        return <Desktop />;
    }
  })();

  return (
    <MotionConfig reducedMotion="user">
      {view}
      <ApprovalPrompt />
    </MotionConfig>
  );
}

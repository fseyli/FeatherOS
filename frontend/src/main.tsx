import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./index.css";
import { applyTheme } from "./lib/theme";
import { installSegSlider } from "./lib/segSlider";

applyTheme();

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing from index.html");

// Gallery share links (#/s/<token>) open without signing in.
const shared = /^#\/s\/([0-9a-f]{48})$/.exec(location.hash);
const PublicShare = lazy(() => import("./apps/gallery/PublicShare").then((m) => ({ default: m.PublicShare })));

createRoot(root).render(
  <StrictMode>
    {shared?.[1] ? (
      <Suspense fallback={null}>
        <PublicShare token={shared[1]} />
      </Suspense>
    ) : (
      <App />
    )}
  </StrictMode>,
);

installSegSlider();

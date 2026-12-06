import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { App } from "./App";

import { watchTheme } from "./lib/theme";

// Light, dark, or follow Windows (Settings -> Appearance), live.
watchTheme();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>
);

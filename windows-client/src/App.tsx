import { useEffect } from "react";
import { callBackend } from "./lib/bridge";
import { MainWindow } from "./MainWindow";
import { Popover } from "./Popover";

/** One bundle, two windows: the tray popup (`?window=popover`) and the main window. */
export function App() {
  const which = new URLSearchParams(window.location.search).get("window") ?? "main";
  useEffect(() => {
    document.body.classList.add(which === "popover" ? "popover-window" : "main-window");
    // Windows 11: let the Mica backdrop show through the window frame.
    if (which === "main")
      void callBackend<boolean>("apply_window_material")
        .then((ok) => ok && document.body.classList.add("mica"))
        .catch(() => {});
  }, [which]);
  return which === "popover" ? <Popover /> : <MainWindow />;
}

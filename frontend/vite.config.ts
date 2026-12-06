import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// During development the daemon runs on :8080 and feather-installer on :8088;
// Vite proxies both APIs so cookies stay same-origin.
const daemon = process.env.FEATHER_DAEMON ?? "http://127.0.0.1:8080";
const installer = process.env.FEATHER_INSTALLER ?? "http://127.0.0.1:8088";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: {
      "/api/installer": { target: installer, changeOrigin: false, ws: true },
      "/api": { target: daemon, changeOrigin: false, ws: true },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    chunkSizeWarningLimit: 800,
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, "index.html"),
        installer: resolve(import.meta.dirname, "installer.html"),
      },
    },
  },
});

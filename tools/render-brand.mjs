#!/usr/bin/env node
// Renders design/brand/*.svg to the PNG/ICO sizes each app needs, using headless Edge/Chrome.
//   node tools/render-brand.mjs
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const brand = path.join(root, "design/brand");
const browsers = [
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "/usr/bin/chromium",
  "/usr/bin/google-chrome",
];
const browser = browsers.find((b) => fs.existsSync(b));
if (!browser) throw new Error("no Edge/Chrome found for rendering");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "feather-brand-"));

function sleep(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

function render(svgName, size, outRel) {
  const svg = fs.readFileSync(path.join(brand, svgName), "utf8");
  const html = path.join(tmp, `r${size}.html`);
  fs.writeFileSync(html, `<!doctype html><html><body style="margin:0;background:transparent">${svg.replace("<svg ", `<svg width="${size}" height="${size}" `)}</body></html>`);
  const out = path.join(root, outRel);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.rmSync(out, { force: true });
  for (let attempt = 0; attempt < 4 && !fs.existsSync(out); attempt++) {
    const profile = fs.mkdtempSync(path.join(tmp, "p-"));
    try {
      execFileSync(browser, [`--user-data-dir=${profile}`, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1", "--default-background-color=00000000", `--window-size=${size},${size}`, `--screenshot=${out}`, `file:///${html.split(path.sep).join("/")}`], { stdio: "ignore", timeout: 30000 });
    } catch {
      /* retried below */
    }
    // Edge's launcher can return before the headless child has written the file.
    for (let waited = 0; waited < 20000 && !fs.existsSync(out); waited += 250) sleep(250);
    if (fs.existsSync(out)) sleep(300);
  }
  if (!fs.existsSync(out)) throw new Error(`render failed: ${outRel}`);
  console.log(`wrote ${outRel}`);
  return out;
}

/** Packs PNGs into a .ico (PNG-compressed entries, Vista+). */
function ico(pngs, outRel) {
  const bufs = pngs.map((p) => fs.readFileSync(p.file));
  const head = Buffer.alloc(6 + 16 * bufs.length);
  head.writeUInt16LE(0, 0);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(bufs.length, 4);
  let off = head.length;
  bufs.forEach((b, i) => {
    const e = 6 + 16 * i;
    const s = pngs[i].size >= 256 ? 0 : pngs[i].size;
    head.writeUInt8(s, e);
    head.writeUInt8(s, e + 1);
    head.writeUInt16LE(1, e + 4);
    head.writeUInt16LE(32, e + 6);
    head.writeUInt32LE(b.length, e + 8);
    head.writeUInt32LE(off, e + 12);
    off += b.length;
  });
  fs.writeFileSync(path.join(root, outRel), Buffer.concat([head, ...bufs]));
  console.log(`wrote ${outRel}`);
}

// Web
fs.copyFileSync(path.join(brand, "favicon.svg"), path.join(root, "frontend/public/favicon.svg"));
render("logo.svg", 180, "frontend/public/apple-touch-icon.png");
render("logo.svg", 192, "frontend/public/icon-192.png");
render("logo.svg", 512, "frontend/public/icon-512.png");

// Windows (Tauri bundle + tray states)
const T = "windows-client/src-tauri/icons";
render("logo.svg", 1024, `${T}/icon.png`);
render("logo.svg", 128, `${T}/128x128.png`);
render("logo.svg", 256, `${T}/128x128@2x.png`);
render("logo.svg", 32, `${T}/32x32.png`);
const icoParts = [16, 24, 32, 48, 64, 256].map((size) => ({ size, file: render(size <= 32 ? "favicon.svg" : "logo.svg", size, `${T}/.ico-${size}.png`) }));
ico(icoParts, `${T}/icon.ico`);
icoParts.forEach((p) => fs.rmSync(p.file));
for (const st of ["online", "offline", "syncing", "attention"]) render(`tray-${st}.svg`, 32, `${T}/tray-${st}.png`);

fs.rmSync(tmp, { recursive: true, force: true });

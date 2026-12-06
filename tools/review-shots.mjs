// Captures review screenshots of the web UI with headless Edge over the
// DevTools protocol. Usage:
//   node tools/review-shots.mjs <baseUrl> <accountJson> <outDir> [page,page]
// accountJson holds {"username","password"} for a local test account.
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [base, accountFile, outDir, only] = process.argv.slice(2);
// Optional 4th argument: a comma-separated list of pages to capture.
const ONLY = only ? only.split(",") : null;
if (!base || !accountFile || !outDir) {
  console.error("usage: node tools/review-shots.mjs <baseUrl> <accountJson> <outDir>");
  process.exit(2);
}
const account = JSON.parse(readFileSync(accountFile, "utf8"));
mkdirSync(outDir, { recursive: true });

const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const PORT = 9333;
const PAGES = ["overview", "files", "apps", "containers", "storage", "backup", "vms", "network", "monitor", "settings", "gallery", "movies", "music"];
const NARROW = ["overview", "gallery", "files", "backup", "monitor", "settings"];
const SIZES = [
  { name: "1440", width: 1440, height: 900, mobile: false, pages: PAGES },
  { name: "1024", width: 1024, height: 768, mobile: false, pages: NARROW },
  { name: "390", width: 390, height: 844, mobile: true, pages: NARROW },
];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const profile = mkdtempSync(join(tmpdir(), "feather-shots-"));
const edge = spawn(EDGE, ["--headless=new", `--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`, "--no-first-run", "--hide-scrollbars", "about:blank"], {
  stdio: "ignore",
});

async function target() {
  for (let i = 0; i < 50; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      const page = list.find((t) => t.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {
      // Edge still starting.
    }
    await sleep(200);
  }
  throw new Error("Edge did not open a page target");
}

const ws = new WebSocket(await target());
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let seq = 0;
const pending = new Map();
ws.addEventListener("message", (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) {
    const { resolve, reject } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
  }
});
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = ++seq;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;

await send("Page.enable");
await send("Page.navigate", { url: base });
await sleep(2500);
const login = await evaluate(
  `fetch('/api/auth/login',{method:'POST',headers:{'content-type':'application/json'},credentials:'same-origin',body:JSON.stringify(${JSON.stringify(account)})}).then(r=>r.status)`,
);
if (login !== 200) throw new Error(`Sign-in failed with HTTP ${login}`);

const written = [];
for (const theme of ["light", "dark"]) {
  await evaluate(`localStorage.setItem('feather-theme','${theme}'); 1`);
  for (const size of SIZES) {
    await send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: size.mobile });
    for (const entry of ONLY ?? size.pages) {
      // "page+open" clicks the first photo after loading (for viewer screenshots).
      const [page, action] = entry.split("+");
      // A hash change alone would not reload the app, so load it fresh.
      await send("Page.navigate", { url: "about:blank" });
      await sleep(150);
      await send("Page.navigate", { url: `${base}/#/${page}` });
      await sleep(3800);
      // The local dev daemon sometimes answers 503 under load; give it one more try.
      if (await evaluate("document.body.innerText.includes(\"not responding\")")) {
        await send("Page.navigate", { url: "about:blank" });
        await sleep(1500);
        await send("Page.navigate", { url: `${base}/#/${page}` });
        await sleep(4500);
      }
      const { cssContentSize } = await send("Page.getLayoutMetrics");
      const height = action ? size.height : Math.min(Math.ceil(cssContentSize.height), 4000);
      if (action === "open") {
        await evaluate("document.querySelector('main button[aria-label^=\"Photo\"]')?.click(); 1");
        await sleep(2500);
      }
      if (action === "player") {
        await evaluate("[...document.querySelectorAll('main main button')].find((b) => /^(Play|Resume)/.test(b.textContent.trim()))?.click(); 1");
        await sleep(2500);
      }
      if (action === "play" || action === "nowplaying") {
        await evaluate("document.querySelector('main main button[aria-label^=\"Play \"]')?.click(); 1");
        await sleep(1500);
        if (action === "nowplaying") {
          await evaluate("document.querySelector('[aria-label=\"Open now playing\"]')?.click(); 1");
          await sleep(2000);
        }
      }
      const shot = await send("Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: !action,
        clip: { x: 0, y: 0, width: size.width, height, scale: 1 },
      });
      const file = join(outDir, `${theme}-${size.name}-${entry.replace(/[/+]/g, "-")}.png`);
      writeFileSync(file, Buffer.from(shot.data, "base64"));
      written.push(file);
    }
  }
}

// Sign-in screen last (signing out ends this session only).
await evaluate(`fetch('/api/auth/logout',{method:'POST',credentials:'same-origin'}).then(r=>r.status)`);
for (const theme of ["light", "dark"]) {
  await evaluate(`localStorage.setItem('feather-theme','${theme}'); 1`);
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await send("Page.navigate", { url: "about:blank" });
  await sleep(150);
  await send("Page.navigate", { url: `${base}/` });
  await sleep(3000);
  const shot = await send("Page.captureScreenshot", { format: "png" });
  const file = join(outDir, `${theme}-1440-signin.png`);
  writeFileSync(file, Buffer.from(shot.data, "base64"));
  written.push(file);
}

ws.close();
edge.kill();
console.log(`${written.length} screenshots written to ${outDir}`);

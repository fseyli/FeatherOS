// Builds design/icons/media-apps/concepts.html: logo concepts for Feather Gallery,
// Movies and Music. Run: node design/icons/media-apps/concepts.mjs
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

// Every concept is drawn on the shared 24px line grid (fill none, round caps).
// Each part is [d, extra attributes]. "fill" parts are solid accents.
const FEATHER = "M20.2 3.8a6 6 0 0 0-8.5 0L5 10.5V19h8.5l6.7-6.7a6 6 0 0 0 0-8.5z";

const MARK = "M20.2 3.8a6 6 0 0 0-8.5 0L5 10.5V19h8.5l6.7-6.7a6 6 0 0 0 0-8.5zM16 8 2 22M17.5 15H9";

// Family rule (set by Gallery C): a familiar object outline, with the Feather mark inside it.
export const CONCEPTS = {
  gallery: {
    name: "Feather Gallery",
    tone: "rose",
    options: [
      {
        id: "C",
        title: "Photo stack (your pick, kept)",
        note: "Two stacked prints; the front print carries the Feather mark. This sets the family style for the other two.",
        parts: [
          ["M7.5 3.5h11a2 2 0 0 1 2 2v9"],
          ["M5 6.5h11a1.5 1.5 0 0 1 1.5 1.5v11A1.5 1.5 0 0 1 16 20.5H5A1.5 1.5 0 0 1 3.5 19V8A1.5 1.5 0 0 1 5 6.5z"],
          [MARK, [4.4, 8.4, 0.5]],
        ],
      },
    ],
  },
  movies: {
    name: "Feather Movies",
    tone: "sand",
    options: [
      {
        id: "D",
        title: "Clapperboard",
        note: "A film clapperboard with the clapper open; the Feather mark is on the board.",
        parts: [
          ["M4 10.5h16V19a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 19z"],
          ["M3.6 6.7 18.8 3.6l.8 3.6L4.4 10.3z"],
          ["M7.6 5.9l2.2 3M12.2 5l2.2 3"],
          [MARK, [7.9, 12, 0.35]],
        ],
      },
      {
        id: "E",
        title: "Cinema ticket",
        note: "An admit-one ticket with notched sides and a tear line; the Feather mark is on the stub.",
        parts: [
          ["M4.5 5.5h15a1 1 0 0 1 1 1v3a2.5 2.5 0 0 0 0 5v3a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1v-3a2.5 2.5 0 0 0 0-5v-3a1 1 0 0 1 1-1z"],
          ["M15.5 5.5v1.6M15.5 11.2v1.6M15.5 16.9v1.6"],
          [MARK, [5.9, 7.7, 0.36]],
        ],
      },
      {
        id: "F",
        title: "Home screen",
        note: "A TV screen on a stand, playing the Feather mark. Says 'watch at home'.",
        parts: [
          ["M5 4h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z"],
          ["M8.5 20.5h7M12 17v3.5"],
          [MARK, [7.4, 5.4, 0.4]],
        ],
      },
    ],
  },
  music: {
    name: "Feather Music",
    tone: "lav",
    options: [
      {
        id: "D",
        title: "Album sleeve",
        note: "A record sliding out of its sleeve; the Feather mark is on the cover. Pairs with the photo stack.",
        parts: [
          ["M13 5.1a7 7 0 0 1 0 13.8M13 9.3a2.8 2.8 0 0 1 0 5.4"],
          ["M4.5 4h9a1.5 1.5 0 0 1 1.5 1.5v13a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 3 18.5v-13A1.5 1.5 0 0 1 4.5 4z"],
          [MARK, [4.5, 7.2, 0.38]],
        ],
      },
      {
        id: "E",
        title: "Headphones",
        note: "Over-ear headphones with the Feather mark between the ear cups.",
        parts: [
          ["M4 15v-3a8 8 0 0 1 16 0v3"],
          ["M4 14.5h2a1.5 1.5 0 0 1 1.5 1.5v3A1.5 1.5 0 0 1 6 20.5H5.5A1.5 1.5 0 0 1 4 19zM20 14.5h-2a1.5 1.5 0 0 0-1.5 1.5v3a1.5 1.5 0 0 0 1.5 1.5h.5a1.5 1.5 0 0 0 1.5-1.5z"],
          [MARK, [7.4, 8.6, 0.4]],
        ],
      },
      {
        id: "F",
        title: "Feather sound",
        note: "The Feather mark sending out sound waves, like a speaker.",
        parts: [
          [MARK, [0.6, 3.4, 0.66]],
          ["M17 9.4a4 4 0 0 1 0 5.2M19.6 6.8a7.6 7.6 0 0 1 0 10.4"],
        ],
      },
    ],
  },
};

const TOKENS = {
  light: { page: "#F4F3F0", card: "#FFFFFF", ink: "#171716", body: "#3E3F3B", muted: "#6E6F69", line: "#E4E3DE",
    rose: ["#F2E1E3", "#8E3B4A"], sand: ["#F1E6D6", "#8A5A1F"], lav: ["#E6E4F4", "#4A4E9C"] },
  dark: { page: "#0A0A0A", card: "#141414", ink: "#F2F1EE", body: "#D6D5D0", muted: "#9C9B95", line: "#262626",
    rose: ["#2B1C1F", "#E3A3AE"], sand: ["#2A2117", "#E0B987"], lav: ["#1F1E2B", "#B3B5E8"] },
};

const glyph = (parts, size, stroke, color) =>
  `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="${color}" stroke-width="${stroke}" stroke-linecap="round" stroke-linejoin="round">${parts
    .map(([d, t]) => (t ? `<path d="${d}" transform="translate(${t[0]} ${t[1]}) scale(${t[2]})" stroke-width="${(stroke / t[2]).toFixed(3)}"/>` : `<path d="${d}"/>`))
    .join("")}</svg>`;

// Stroke tracks size like the live icon set: big tiles get a slightly lighter line.
const strokeFor = (px) => (px >= 64 ? 1.6 : px >= 20 ? 1.8 : 2);

function tile(parts, px, bg, fg, ring) {
  const r = Math.round(px * 0.29);
  const icon = Math.round(px * 0.56);
  return `<span class="tile" style="width:${px}px;height:${px}px;border-radius:${r}px;background:${bg};${ring ? `box-shadow:inset 0 0 0 1px ${ring}` : ""}">${glyph(parts, icon, strokeFor(icon), fg)}</span>`;
}

function section(theme) {
  const t = TOKENS[theme];
  const apps = Object.values(CONCEPTS)
    .map((app) => {
      const [soft, inkTone] = t[app.tone];
      const cards = app.options
        .map(
          (o) => `
      <article class="card">
        <header><span class="badge">${o.id}</span><h3>${o.title}</h3></header>
        <div class="hero">
          ${tile(o.parts, 112, soft, inkTone)}
          ${tile(o.parts, 112, theme === "dark" ? "#000" : t.ink, theme === "dark" ? "#F2F1EE" : "#FFFFFF", theme === "dark" ? t.line : "")}
        </div>
        <div class="sizes">
          ${tile(o.parts, 48, soft, inkTone)}
          ${tile(o.parts, 36, soft, inkTone)}
          <span class="glyph">${glyph(o.parts, 24, 1.8, t.ink)}</span>
          <span class="glyph">${glyph(o.parts, 20, 1.8, t.ink)}</span>
          <span class="glyph">${glyph(o.parts, 16, 2, t.ink)}</span>
        </div>
        <p>${o.note}</p>
      </article>`,
        )
        .join("");
      return `<section class="app"><h2>${app.name}</h2><div class="grid">${cards}</div></section>`;
    })
    .join("");
  return `<main class="${theme}" style="--page:${t.page};--card:${t.card};--ink:${t.ink};--body:${t.body};--muted:${t.muted};--line:${t.line}">
  <div class="top"><span class="logo">${glyph([[FEATHER], ["M16 8 2 22M17.5 15H9"]], 22, 1.9, "#fff")}</span>
  <div><h1>Media app logo concepts, round 2</h1><p>${theme === "dark" ? "Dark" : "Light"} theme · Each card: launcher tile in the app colour and on black, then 48 / 36 px tiles and the 24 / 20 / 16 px line icon used in sidebars and tab bars.</p></div></div>
  ${apps}</main>`;
}

const css = `*{box-sizing:border-box;margin:0}body{font-family:"Inter","Segoe UI",system-ui,sans-serif}
main{background:var(--page);color:var(--body);padding:40px 48px 48px;width:1440px}
.top{display:flex;gap:16px;align-items:center;margin-bottom:28px}
.logo{width:48px;height:48px;border-radius:16px;background:#171716;display:grid;place-items:center}
.dark .logo{background:#000;box-shadow:inset 0 0 0 1px var(--line)}
h1{font-size:26px;font-weight:800;color:var(--ink);letter-spacing:-.02em}.top p{font-size:14px;color:var(--muted);margin-top:4px}
.app{margin-top:26px}h2{font-size:17px;font-weight:700;color:var(--ink);margin-bottom:12px}
.grid{display:grid;grid-template-columns:repeat(4,1fr);gap:16px}
.card{background:var(--card);border-radius:28px;padding:20px;box-shadow:inset 0 0 0 1px var(--line)}
.card header{display:flex;align-items:center;gap:10px}
.badge{width:26px;height:26px;border-radius:9px;background:var(--ink);color:var(--page);display:grid;place-items:center;font-size:13px;font-weight:800}
h3{font-size:15px;font-weight:700;color:var(--ink)}
.hero{display:flex;gap:16px;margin-top:18px}
.sizes{display:flex;gap:14px;align-items:center;margin-top:16px;padding-top:16px;border-top:1px dashed var(--line)}
.tile{display:grid;place-items:center;flex:none}.glyph{display:grid;place-items:center;width:36px;height:36px}
.card p{font-size:13px;line-height:1.5;color:var(--muted);margin-top:14px}`;

const html = `<!doctype html><html><head><meta charset="utf-8"><title>Feather media app logo concepts</title><style>${css}</style></head><body>${section("light")}${section("dark")}</body></html>`;
const out = join(dirname(fileURLToPath(import.meta.url)), "concepts.html");
writeFileSync(out, html);
console.log(`wrote ${out}`);

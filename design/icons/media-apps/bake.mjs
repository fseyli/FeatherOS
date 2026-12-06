// Bakes the approved media app logos (Gallery C, Movies D, Music F) into single
// 24px path strings and writes them into design/icons/feather.icons.json as
// app-gallery, app-movies and app-music. Then run `node tools/gen-tokens.mjs`.
// Run: node design/icons/media-apps/bake.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { CONCEPTS } from "./concepts.mjs";

const APPROVED = { gallery: "C", movies: "D", music: "F" };

const num = (n) => {
  const s = (Math.round(n * 100) / 100).toString();
  return s === "-0" ? "0" : s;
};

// Applies translate(tx ty) scale(s) to a path. Handles the commands the icon set uses.
function transform(d, tx, ty, s) {
  const tokens = d.match(/[a-zA-Z]|-?\d*\.?\d+(?:e-?\d+)?/g);
  const ARGS = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7, Z: 0 };
  let out = "";
  let i = 0;
  let cmd = "";
  while (i < tokens.length) {
    if (/[a-zA-Z]/.test(tokens[i])) {
      cmd = tokens[i++];
      out += cmd;
      if (cmd.toUpperCase() === "Z") continue;
    } else if (cmd === "M") cmd = "L";
    else if (cmd === "m") cmd = "l";
    const up = cmd.toUpperCase();
    const abs = cmd === up;
    const a = tokens.slice(i, i + ARGS[up]).map(Number);
    i += ARGS[up];
    const X = (v) => num(abs ? v * s + tx : v * s);
    const Y = (v) => num(abs ? v * s + ty : v * s);
    let parts;
    if (up === "H") parts = [X(a[0])];
    else if (up === "V") parts = [Y(a[0])];
    else if (up === "A") parts = [num(a[0] * s), num(a[1] * s), a[2], a[3], a[4], X(a[5]), Y(a[6])];
    else parts = a.map((v, k) => (k % 2 === 0 ? X(v) : Y(v)));
    out += parts.join(" ").replace(/ -/g, "-") + " ";
  }
  return out.replace(/ ([a-zA-Z])/g, "$1").trim();
}

const baked = {};
for (const [app, id] of Object.entries(APPROVED)) {
  const option = CONCEPTS[app].options.find((o) => o.id === id);
  baked[`app-${app}`] = option.parts.map(([d, t]) => (t ? transform(d, t[0], t[1], t[2]) : d)).join("");
}

const file = join(dirname(fileURLToPath(import.meta.url)), "../feather.icons.json");
const json = JSON.parse(readFileSync(file, "utf8"));
Object.assign(json.icons, baked);
writeFileSync(file, JSON.stringify(json, null, 2) + "\n");
for (const [k, v] of Object.entries(baked)) console.log(`${k}: ${v}`);

import type { Recipe } from "./api";

/** Mirrors `tone()` in backend/src/media/edit.rs, so previews match exports. */
export function tone(r: Recipe, rgb: [number, number, number]): [number, number, number] {
  let [red, g, b] = rgb;
  const gain = 2 ** r.exposure;
  red *= gain * (1 + 0.15 * r.temperature);
  g *= gain * (1 - 0.15 * r.tint);
  b *= gain * (1 - 0.15 * r.temperature);
  const lum = (x: number, y: number, z: number) => Math.min(1, Math.max(0, 0.2126 * x + 0.7152 * y + 0.0722 * z));
  let l = lum(red, g, b);
  const lift = 0.25 * r.shadows * (1 - l) ** 2 + 0.25 * r.highlights * l ** 2;
  red += lift;
  g += lift;
  b += lift;
  const k = 1 + r.contrast;
  red = (red - 0.5) * k + 0.5;
  g = (g - 0.5) * k + 0.5;
  b = (b - 0.5) * k + 0.5;
  l = lum(red, g, b);
  if (r.grayscale) return [l, l, l];
  const s = 1 + r.saturation;
  const c = (v: number) => Math.min(1, Math.max(0, v));
  return [c(l + (red - l) * s), c(l + (g - l) * s), c(l + (b - l) * s)];
}

export function straightenScale(w: number, h: number, degrees: number) {
  const t = (Math.abs(degrees) * Math.PI) / 180;
  return Math.cos(t) + (Math.max(w, h) / Math.max(1, Math.min(w, h))) * Math.sin(t);
}

function hasTone(r: Recipe) {
  return r.exposure !== 0 || r.contrast !== 0 || r.highlights !== 0 || r.shadows !== 0 || r.saturation !== 0 || r.temperature !== 0 || r.tint !== 0 || r.grayscale;
}

/**
 * Renders the recipe onto a canvas from a source image. `withCrop: false`
 * shows the whole (rotated, straightened) frame so the crop can be drawn.
 */
export function render(img: HTMLImageElement, r: Recipe, canvas: HTMLCanvasElement, withCrop = true) {
  const turned = r.rotate === 90 || r.rotate === 270;
  const w = turned ? img.naturalHeight : img.naturalWidth;
  const h = turned ? img.naturalWidth : img.naturalHeight;
  const frame = document.createElement("canvas");
  frame.width = w;
  frame.height = h;
  const f = frame.getContext("2d");
  if (!f) return;
  f.imageSmoothingQuality = "high";
  f.translate(w / 2, h / 2);
  if (Math.abs(r.straighten) > 0.01) {
    const s = straightenScale(w, h, r.straighten);
    f.rotate((r.straighten * Math.PI) / 180);
    f.scale(s, s);
  }
  f.scale(r.flipH ? -1 : 1, r.flipV ? -1 : 1);
  f.rotate((r.rotate * Math.PI) / 180);
  f.drawImage(img, -img.naturalWidth / 2, -img.naturalHeight / 2);
  const c = withCrop && r.crop ? r.crop : { x: 0, y: 0, w: 1, h: 1 };
  const cx = Math.round(c.x * w);
  const cy = Math.round(c.y * h);
  const cw = Math.max(1, Math.round(c.w * w));
  const ch = Math.max(1, Math.round(c.h * h));
  canvas.width = cw;
  canvas.height = ch;
  const out = canvas.getContext("2d", { willReadFrequently: true });
  if (!out) return;
  out.drawImage(frame, cx, cy, cw, ch, 0, 0, cw, ch);
  if (!hasTone(r)) return;
  const data = out.getImageData(0, 0, cw, ch);
  const px = data.data;
  for (let i = 0; i < px.length; i += 4) {
    const [a, b2, d] = tone(r, [px[i]! / 255, px[i + 1]! / 255, px[i + 2]! / 255]);
    px[i] = Math.round(a * 255);
    px[i + 1] = Math.round(b2 * 255);
    px[i + 2] = Math.round(d * 255);
  }
  out.putImageData(data, 0, 0);
}

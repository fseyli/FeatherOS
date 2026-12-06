/**
 * Justified rows: every photo keeps its aspect ratio, rows fill the width,
 * and each row's height lands near the target. The last row is not stretched.
 */
export interface Box {
  index: number;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Laid {
  boxes: Box[];
  height: number;
}

export function aspect(w: number | null, h: number | null) {
  if (!w || !h) return 1;
  // Keep extreme panoramas and slivers usable.
  return Math.min(4, Math.max(0.4, w / h));
}

export function justify(aspects: number[], width: number, target: number, gap: number): Laid {
  const boxes: Box[] = [];
  let y = 0;
  let row: number[] = [];
  let sum = 0;
  const flush = (last: boolean) => {
    if (!row.length) return;
    const room = width - gap * (row.length - 1);
    let h = room / sum;
    if (last && h > target * 1.25) h = target;
    let x = 0;
    for (const i of row) {
      const w = aspects[i]! * h;
      boxes.push({ index: i, x, y, w, h });
      x += w + gap;
    }
    y += h + gap;
    row = [];
    sum = 0;
  };
  aspects.forEach((a, i) => {
    row.push(i);
    sum += a;
    // Close the row once it would be shorter than the target.
    if ((width - gap * (row.length - 1)) / sum <= target) flush(false);
  });
  flush(true);
  return { boxes, height: Math.max(0, y - gap) };
}

/** Estimated height of a month before its items load, from its count. */
export function estimate(count: number, width: number, target: number, gap: number) {
  const perRow = Math.max(1, Math.round(width / (target * 1.25 + gap)));
  return Math.ceil(count / perRow) * (target + gap);
}

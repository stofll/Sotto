import { hash } from "./fillPainters";
import { bayerThreshold, clamp01, oklchToRgb } from "./pixelDither";

const PITCH = 1.8;
export const SPILL = 4; // Transparent space on each side inside the native window.
export const FALL_SECONDS = 0.96;

type Cell = {
  x: number; y: number; arc: number; depth: number; seed: number; scatter: number; cluster: number; threshold: number;
  baseX: number; onBase: boolean; weight: number;
};
type Sweep = { head: number; fromLevel?: number; progress?: number };
export type HighlightFrame = { level: number } | Sweep;

const ENTRY_SECONDS = .9;
const smooth = (t: number) => t * t * (3 - 2 * t);
// Integral of smoothstep: the head accelerates continuously up to the normal lap speed.
const travel = (t: number) => t ** 3 * (1 - .5 * t);

export function advanceSweep(state: Sweep, seconds: number, pace: number) {
  const before = state.progress ?? 1;
  const after = Math.min(1, before + seconds / ENTRY_SECONDS);
  const cruising = Math.max(0, seconds - (1 - before) * ENTRY_SECONDS);
  state.head = (state.head + (ENTRY_SECONDS * (travel(after) - travel(before)) + cruising) * pace / 2.35) % 1;
  state.progress = after;
}

/** A stationary lattice inside the rounded rectangle. Arc length starts at bottom centre. */
export function pillCells(width: number, height: number, radius: number) {
  const r = Math.min(width / 2, height / 2, radius);
  const flatX = width / 2 - r, flatY = height / 2 - r;
  const quarter = flatX + Math.PI * r / 2 + flatY;
  const cells: Cell[] = [];
  for (let row = 0; row * PITCH < height; row++) {
    for (let col = 0; col * PITCH < width; col++) {
      const x = (col + 0.5) * PITCH, y = (row + 0.5) * PITCH;
      const dx = Math.abs(x - width / 2) - flatX, dy = Math.abs(y - height / 2) - flatY;
      const depth = r - Math.hypot(Math.max(0, dx), Math.max(0, dy)) - Math.min(0, Math.max(dx, dy));
      if (depth < 0 || depth > 10) continue;
      const along = dx <= 0 ? Math.abs(x - width / 2) : dy <= 0 ? quarter - Math.abs(y - height / 2)
        : flatX + r * Math.atan2(dx, dy);
      const half = y >= height / 2 ? along : 2 * quarter - along;
      const arc = (x <= width / 2 ? half : 4 * quarter - half) / (4 * quarter);
      const seed = hash(col, row);
      cells.push({
        x: x + SPILL, y: y + SPILL, arc, depth, seed,
        baseX: (x - width / 2) / (width / 2), onBase: y >= height - 5 && Math.abs(x - width / 2) <= flatX,
        weight: hash(col + 17, row + 59),
        scatter: hash(row + 31, col + 73), cluster: hash(col >> 2, row >> 1),
        threshold: .55 * seed + .45 * bayerThreshold(col, row),
      });
    }
  }
  return cells;
}

// A spectral fringe with occasional nearly white facets. The canvas is tinted
// by the overlay hue in CSS, so a palette edit also updates a paused preview.
const shades = [0.76, 0.86, 0.96].map((light, band) =>
  Array.from({ length: 96 }, (_, i) => `rgb(${oklchToRgb(light, [.18, .15, .065][band], i * 360 / 96).join(" ")})`));

const voiceShades = Array.from({ length: 96 }, (_, i) => `rgb(${oklchToRgb(.8, .075, i * 360 / 96).join(" ")})`);

export function paintPillPixels(ctx: CanvasRenderingContext2D, cells: Cell[], frame: HighlightFrame, fall: number) {
  // Both layers use the same lattice. Keep the last recording level until the sweep takes over,
  // including when insertion interrupts the entrance.
  const blend = "head" in frame ? smooth(frame.progress ?? 1) : 0;
  if (blend < 1) {
    const level = "level" in frame ? frame.level : frame.fromLevel ?? 0;
    paintBand(ctx, cells, { level }, fall, 1 - blend);
  }
  if ("head" in frame && blend > 0) paintBand(ctx, cells, frame, fall, blend);
  ctx.globalAlpha = 1;
}

function paintBand(ctx: CanvasRenderingContext2D, cells: Cell[], frame: HighlightFrame, fall: number, opacity: number) {
  const listening = "level" in frame;
  for (const cell of cells) {
    let strength: number, hue: number;
    if (listening) {
      if (!cell.onBase) continue;
      // The centre and hue stay fixed. Only the width and density follow the smoothed voice.
      const distance = cell.baseX / (.26 + .43 * frame.level);
      strength = (.85 + .32 * frame.level) * Math.exp(-distance * distance - cell.depth / 4.2);
      hue = 285 + 48 * cell.baseX;
    } else {
      const delta = ((cell.arc - frame.head + 1.5) % 1) - .5;
      const spread = delta < 0 ? .27 : .065;
      const envelope = Math.exp(-((delta / spread) ** 2));
      strength = (.075 + 1.46 * envelope) * Math.exp(-cell.depth / (1.6 + (3.4 + 3.8 * cell.cluster) * envelope));
      hue = 72 + 980 * delta;
    }

    const alpha = clamp01((strength - cell.threshold * .83) * 3.3) * Math.min(1, .2 + strength);
    if (alpha < .024) continue;
    let x = cell.x, y = cell.y, flight = 0;
    if (fall > 0) {
      // Small patches loosen together, with an independent release time within each patch.
      // Weight sets acceleration and lifetime; light grains flutter close to their column.
      const delay = .24 * cell.cluster + .15 * cell.scatter + .045 * (1 - cell.weight);
      const age = Math.max(0, fall - delay);
      flight = clamp01(age / (.49 - .13 * cell.weight));
      if (flight === 1) continue;
      const sway = Math.sin(flight * Math.PI * (1.3 + cell.scatter)) * Math.sin(Math.PI * flight);
      x += sway * (cell.seed - .5) * (4 - 2 * cell.weight);
      y += age * (2 + 9 * cell.weight + age * (82 + 320 * cell.weight));
    }
    hue += 39 * (cell.cluster - .5) + 22 * (cell.seed - .5) + 3 * cell.depth;
    const colour = ((Math.round(hue * 96 / 360) % 96) + 96) % 96;
    const tone = cell.seed < strength * .44 && cell.depth < 3.5 ? 2 : cell.seed < .57 ? 1 : 0;
    ctx.fillStyle = listening ? voiceShades[colour] : shades[tone][colour];
    if (alpha > .6 && flight === 0) {
      ctx.globalAlpha = opacity * alpha * .018;
      ctx.fillRect(x - 3, y - 3, 6, 6);
    }
    ctx.globalAlpha = opacity * alpha * (listening ? .78 : 1) * (1 - flight * flight);
    const size = (1 + .56 * Math.min(1, strength) + .18 * cell.seed) * (1 - .55 * flight);
    ctx.fillRect(x - size / 2, y - size / 2, size, size);
  }
}

import { describe, expect, it } from "vitest";
import { advanceSweep, paintPillPixels, pillCells, type HighlightFrame } from "./pillPixels";

const cells = pillCells(272, 52, 26);

function dots(frame: HighlightFrame, at = 0, field = cells) {
  const result: { x: number; y: number; alpha: number; colour: string }[] = [];
  const ctx = {
    globalAlpha: 1, fillStyle: "",
    fillRect(x: number, y: number, w: number, h: number) {
      if (w < 6 && this.globalAlpha > 0) result.push({ x: x + w / 2, y: y + h / 2, alpha: this.globalAlpha, colour: this.fillStyle });
    },
  };
  paintPillPixels(ctx as CanvasRenderingContext2D, field, frame, at);
  return result;
}

describe("pill highlight transitions", () => {
  it("starts the sweep with the exact last voice pixels, including their colour and opacity", () => {
    for (const level of [0, .4, 1]) {
      expect(dots({ head: 0, fromLevel: level, progress: 0 })).toEqual(dots({ level }));
    }
  });

  it("builds up to cruising speed even when frames are delayed", () => {
    const sweep = { head: 0, progress: 0 };
    const steps = [];
    for (let i = 0; i < 5; i++) {
      const before = sweep.head;
      advanceSweep(sweep, .3, 1);
      steps.push(sweep.head - before);
    }
    expect(steps[0]).toBeLessThan(steps[1]);
    expect(steps[1]).toBeLessThan(steps[2]);
    expect(steps[2]).toBeLessThan(steps[3]);
    expect(steps[3]).toBeCloseTo(steps[4], 10);
    const delayed = { head: 0, progress: 0 };
    advanceSweep(delayed, 1.5, 1);
    expect(delayed.head).toBeCloseTo(sweep.head, 10);
  });

  it("drops grains from their own columns with varied downward travel", () => {
    const distances: number[] = [];
    for (const cell of cells) {
      const [grain] = dots({ head: .47 }, .36, [cell]);
      if (!grain) continue;
      expect(Math.abs(grain.x - cell.x)).toBeLessThan(2.5);
      const drop = grain.y - cell.y;
      expect(drop).toBeGreaterThanOrEqual(-1e-8);
      distances.push(drop);
    }
    expect(Math.max(...distances) - Math.min(...distances)).toBeGreaterThan(10);
  });
});

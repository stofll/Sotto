import { useEffect, useMemo, useRef } from "react";
import { easeStep, frameRunner, onFrame } from "./frameClock";
import type { LevelSource } from "./levelSource";
import { FALL_SECONDS, SPILL, advanceSweep, paintPillPixels, pillCells, type HighlightFrame } from "./pillPixels";

type Props = {
  width: number; height: number; radius: number; phase: "recording" | "processing" | "pasted" | "error";
  source: LevelSource; pace: number; quiet?: boolean; still?: boolean;
};

export function PillHighlight({ width, height, radius, phase, source, pace, quiet, still }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  const cells = useMemo(() => pillCells(width, height, radius), [width, height, radius]);
  // The fall releases the exact lit cells from the last frame, even on a short dictation.
  const frame = useRef<HighlightFrame>({ head: .68 });
  const w = width + 2 * SPILL, h = height + 2 * SPILL;

  useEffect(() => {
    const canvas = ref.current, ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.round(w * ratio);
    canvas.height = Math.round(h * ratio);
    ctx.setTransform(canvas.width / w, 0, 0, canvas.height / h, 0, 0);
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    let stop: (() => void) | undefined;

    const start = () => {
      stop?.();
      const clear = () => ctx.clearRect(0, 0, w, h);
      const paint = (fall = 0) => {
        clear();
        paintPillPixels(ctx, cells, frame.current, fall);
      };
      const reduced = motion.matches || !!quiet;
      if (phase === "pasted" && reduced) { clear(); return; }
      if (phase === "error") {
        frame.current = { error: true };
      } else if (phase === "recording") {
        frame.current = { level: still || motion.matches ? .35 : 0 };
      } else if (phase === "processing") {
        const previous = frame.current;
        if ("level" in previous) frame.current = { head: 0, fromLevel: previous.level, progress: 0 };
        else if ("error" in previous) frame.current = { head: .68 };
        if ((still || motion.matches) && "head" in frame.current) frame.current.progress = 1;
      }
      paint(still && phase === "pasted" ? .32 : still && phase === "error" ? .28 : 0);
      if (still || motion.matches || (quiet && phase === "error")) return;
      const began = performance.now();
      let last = began;
      const state = frame.current;
      if ("level" in state && phase === "recording") {
        let target = 0, received = began;
        const runner = frameRunner((now) => {
          const elapsed = now - last;
          if (elapsed < 28) return;
          const level = now - received < 150 ? target : 0;
          state.level += (level - state.level) * easeStep(Math.min(80, elapsed) / 1000, level > state.level ? .075 : .26);
          state.time = (now - began) / 1000;
          last = now;
          paint();
        }, 1700);
        const unsubscribe = source((level) => {
          received = performance.now();
          target = level;
          runner.wake();
        });
        stop = () => { unsubscribe(); runner.stop(); };
        return;
      }
      stop = onFrame((now) => {
        const elapsed = now - last;
        if (elapsed < 28) return;
        last = now;
        const age = Math.max(0, now - began) / 1000;
        if (phase === "processing" && "head" in state) {
          advanceSweep(state, elapsed / 1000, pace);
          paint();
        } else if (age < FALL_SECONDS) {
          paint(age);
        } else {
          clear();
          stop?.();
        }
      });
    };
    start();
    motion.addEventListener("change", start);
    return () => { motion.removeEventListener("change", start); stop?.(); };
  }, [w, h, phase, cells, source, pace, quiet, still]);

  return <canvas className="ovs-pill-highlight" data-error={phase === "error" ? "1" : undefined} ref={ref} style={{ width: w, height: h }} aria-hidden="true"/>;
}

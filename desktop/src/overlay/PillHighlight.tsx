import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { easeStep, frameRunner, onFrame } from "./frameClock";
import type { LevelSource } from "./levelSource";
import { FALL_SECONDS, SPILL, advanceSweep, paintPillPixels, pillCells, type HighlightFrame } from "./pillPixels";

type Props = {
  width: number; height: number; radius: number; phase: "recording" | "processing" | "pasted" | "error";
  source: LevelSource; pace: number; shellRef?: RefObject<HTMLDivElement | null>; quiet?: boolean; still?: boolean;
};

export function PillHighlight({ width, height, radius, phase, source, pace, shellRef, quiet, still }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  // Follow the shell's rendered box while it animates width/height (e.g. island or streaming pill);
  // on pasted keep the last lit box so falling pixels release from where they stood instead of jumping.
  const [box, setBox] = useState<[number, number]>([width, height]);
  useEffect(() => {
    if (phase === "pasted" && !still) return;
    setBox([width, height]);
    const el = shellRef?.current;
    if (!el || still || typeof ResizeObserver === "undefined") return;
    const sync = () => {
      const w = Math.round(el.offsetWidth), h = Math.round(el.offsetHeight);
      if (w > 0 && h > 0) setBox((prev) => prev[0] === w && prev[1] === h ? prev : [w, h]);
    };
    const observer = new ResizeObserver(sync);
    observer.observe(el);
    return () => observer.disconnect();
  }, [width, height, phase, still, shellRef]);
  const [liveW, liveH] = box;
  const cells = useMemo(() => pillCells(liveW, liveH, radius), [liveW, liveH, radius]);
  // The fall releases the exact lit cells from the last frame, even on a short dictation.
  const frame = useRef<HighlightFrame>({ head: .68 });
  const w = liveW + 2 * SPILL, h = liveH + 2 * SPILL;

  // Clear the previous frame before the pasted state paints with reduced motion.
  useLayoutEffect(() => {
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
      if (phase === "pasted" && "error" in frame.current) {
        // Switching directly from Error to Inserted in the constructor must not replay error crumble.
        frame.current = { head: .68 };
      }
      if (phase === "error") {
        frame.current = { error: true };
      } else if (phase === "recording") {
        // Preserve live voice level and wave phase when the shell resizes mid-recording (e.g. streaming draft opens).
        if (still || motion.matches) frame.current = { level: .35 };
        else if (!("level" in frame.current)) frame.current = { level: 0, time: 0 };
      } else if (phase === "processing") {
        const previous = frame.current;
        if ("level" in previous) frame.current = { head: 0, fromLevel: previous.level, fromTime: previous.time, progress: 0 };
        else if ("error" in previous) frame.current = { head: .68 };
        if ((still || motion.matches) && "head" in frame.current) frame.current.progress = 1;
      }
      paint(still && phase === "pasted" ? .32 : still && phase === "error" ? .28 : 0);
      if (still || motion.matches || (quiet && phase === "error")) return;
      const began = performance.now();
      let last = began;
      const state = frame.current;
      if ("level" in state && phase === "recording") {
        const timeBase = began - (state.time ?? 0) * 1000;
        let target = state.level, received = began;
        const runner = frameRunner((now) => {
          const elapsed = now - last;
          if (elapsed < 28) return;
          const level = now - received < 150 ? target : 0;
          state.level += (level - state.level) * easeStep(Math.min(80, elapsed) / 1000, level > state.level ? .075 : .26);
          state.time = (now - timeBase) / 1000;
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

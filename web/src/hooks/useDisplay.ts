import { useLayoutEffect, useRef } from "react";
import type { DisplayFrame } from "../session/transport";

export function useDisplay() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const pending = useRef<DisplayFrame | null>(null);

  function showFrame({ buffer, width, height, flags }: DisplayFrame) {
    const target = canvas.current;
    if (!target) return;
    pending.current = null;
    if (target.width !== width) target.width = width;
    if (target.height !== height) target.height = height;
    target.title = ["ST7789", ...(flags & 1 ? [] : ["panel off"]), ...(flags & 2 ? [] : ["backlight off"])].join(" · ");
    target.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(buffer), width, height), 0, 0);
  }

  useLayoutEffect(() => {
    if (pending.current) showFrame(pending.current);
  });
  return { canvas, showFrame, joinDisplay(frame: DisplayFrame | null) { pending.current = frame; } };
}

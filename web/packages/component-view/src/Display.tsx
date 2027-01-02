import type { Ref } from "react";

/** `width` and `height` are the resolution of the panel in pixels. */
export function Display({ ref, on = true, width = 240, height = 240 }: { ref?: Ref<HTMLCanvasElement>; on?: boolean; width?: number; height?: number }) {
  return <canvas className="st7789" ref={ref} width={width} height={height} aria-label="ST7789" data-on={on} />;
}

import type { Ref } from "react";

export function Display({ ref, on = true }: { ref?: Ref<HTMLCanvasElement>; on?: boolean }) {
  return <canvas className="st7789" ref={ref} width={240} height={240} aria-label="ST7789" data-on={on} />;
}

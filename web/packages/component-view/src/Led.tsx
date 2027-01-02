export function Led({ name, on }: { name: string; on: boolean }) {
  return <output className="part-led" aria-label={name + " LED"} data-on={on}>{on ? "on" : "off"}</output>;
}

const PANEL = 320;

export function PixelStrip({ width, rgb }: { width: number; rgb: number[] }) {
  const gap = width > 16 ? 2 : 3;
  // A wide panel keeps its shape with smaller pixels, down to a size that the eye can tell apart.
  const size = Math.max(4, Math.min(16, Math.floor((PANEL - 12 + gap) / width) - gap));
  return <div role="group" aria-label="WS2812 pixels" tabIndex={0}
    style={{ display: "grid", gridTemplateColumns: `repeat(${width}, ${size}px)`, gap, padding: 6, background: "#18222a", maxWidth: PANEL, maxHeight: PANEL, overflow: "auto" }}>
    {Array.from({ length: rgb.length / 3 }, (_, index) => {
      const colour = "#" + rgb.slice(index * 3, index * 3 + 3).map(n => n.toString(16).padStart(2, "0")).join("");
      const label = `Pixel ${index + 1}, ${colour}`;
      return <span key={index} role="img" aria-label={label} title={label}
        style={{ height: size, borderRadius: size / 4, backgroundColor: colour, boxShadow: "inset 0 0 0 1px #ffffff50" }} />;
    })}
  </div>;
}

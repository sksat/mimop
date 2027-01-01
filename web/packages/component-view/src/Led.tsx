export function Led({ name, on }: { name: string; on: boolean }) {
  return <output className="part-led" aria-label={name + " LED"} data-on={on}>{on ? "on" : "off"}</output>;
}

export function PixelStrip({ width, rgb }: { width: number; rgb: number[] }) {
  return <div role="group" aria-label="WS2812 pixels" tabIndex={0}
    style={{ display: "grid", gridTemplateColumns: `repeat(${width}, 16px)`, gap: 3, padding: 6, background: "#18222a", maxWidth: 320, maxHeight: 320, overflow: "auto" }}>
    {Array.from({ length: rgb.length / 3 }, (_, index) => {
      const colour = "#" + rgb.slice(index * 3, index * 3 + 3).map(n => n.toString(16).padStart(2, "0")).join("");
      const label = `Pixel ${index + 1}, ${colour}`;
      return <span key={index} role="img" aria-label={label} title={label}
        style={{ height: 16, borderRadius: 4, backgroundColor: colour, boxShadow: "inset 0 0 0 1px #ffffff50" }} />;
    })}
  </div>;
}

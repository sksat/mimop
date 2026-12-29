// @ts-expect-error The app tsconfig omits Node types; Vitest supplies this at runtime.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PIN_COLORS, PIN_NUMBER_COLORS, PIN_TEXT_COLORS } from "../components/board/pinColors";

const css = readFileSync("src/styles/workbench.css", "utf8");
const root = css.match(/:root\s*\{([^}]+)\}/)?.[1] ?? "";
const tokens = Object.fromEntries([...root.matchAll(/--([\w-]+):\s*(#[\da-fA-F]{3,6})\s*;/g)].map((match) => [match[1], match[2]]));

function luminance(hex: string): number {
  const full = hex.length === 4 ? hex.slice(1).split("").map((c) => c + c) : hex.slice(1).match(/../g)!;
  const rgb = full.map((value) => {
    const c = parseInt(value, 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
}
function contrast(fg: string, bg: string): number {
  const values = [luminance(fg), luminance(bg)].sort((a, b) => b - a);
  return (values[0] + 0.05) / (values[1] + 0.05);
}

describe("chrome contrast", () => {
  const pairs = [
    ...["text-primary", "text-secondary", "text-muted"].flatMap((fg) =>
      ["bg-workbench", "bg-surface", "bg-panel"].map((bg) => [fg, bg])),
    ["text-primary", "bg-button"], ["accent-green", "bg-button"],
    ["accent-orange", "bg-button"], ["text-warning", "bg-warning"],
    ["text-error", "bg-error"], ["text-info", "bg-info"],
    ["uart-output-text", "uart-output-bg"],
    ["uart-placeholder", "uart-input-bg"],
    ["led-green-on", "bg-workbench"],
  ];
  it.each(pairs)("%s on %s is at least 4.5:1", (fg, bg) => {
    expect(tokens[fg]).toBeDefined();
    expect(tokens[bg]).toBeDefined();
    expect(contrast(tokens[fg], tokens[bg])).toBeGreaterThanOrEqual(4.5);
  });
  it("pin numbers are at least 4.5:1", () => {
    expect(contrast(PIN_NUMBER_COLORS.text, PIN_NUMBER_COLORS.box)).toBeGreaterThanOrEqual(4.5);
  });
  it.each(Object.keys(PIN_COLORS) as (keyof typeof PIN_COLORS)[])("pin %s label is at least 4.5:1", (pin) => {
    expect(contrast(PIN_TEXT_COLORS[pin], PIN_COLORS[pin])).toBeGreaterThanOrEqual(4.5);
  });
});

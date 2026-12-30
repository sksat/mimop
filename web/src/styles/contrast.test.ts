// @ts-expect-error The app tsconfig omits Node types; Vitest supplies this at runtime.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { pinColors } from "@sksat/mimop-component-view";

const { PIN_COLORS, PIN_NUMBER_COLORS, PIN_TEXT_COLORS } = pinColors;

const css = readFileSync("src/styles/theme.css", "utf8");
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

describe.each(["light", "dark"])("%s theme", (mode) => {
  const block = css.split(mode === "light" ? ":root {" : ':root[data-theme="dark"] {')[1].split("}")[0];
  const tokens = Object.fromEntries([...block.matchAll(/--([\w-]+):\s*(#[\da-fA-F]{6});/g)]
    .map((match) => [match[1], match[2]]));
  const surfaces = ["bg", "panel", "sub"];
  const pairs = [
    ...["text", "muted", "run", "halt", "drive", "dbg"].flatMap(fg =>
      [...surfaces, "field", "ctl-bg"].map(bg => [fg, bg])),
    ["text", "ctl-hover"], ["accent-text", "accent-weak"],
    ["go-fg", "go"], ["hold-fg", "hold"], ["term-fg", "term-bg"],
  ];
  it.each(pairs)("%s on %s reaches 4.5:1", (fg, bg) => {
    expect(contrast(tokens[fg], tokens[bg])).toBeGreaterThanOrEqual(4.5);
  });
  const edges = [
    ...["line-strong", "go-edge", "hold-edge", "accent"].flatMap(fg => surfaces.map(bg => [fg, bg])),
    ["line-strong", "field"], ["line-strong", "ctl-bg"], ["line-strong", "term-bg"],
    ["muted", "ctl-hover"],
  ];
  it.each(edges)("%s boundary against %s reaches 3:1", (fg, bg) => {
    expect(contrast(tokens[fg], tokens[bg])).toBeGreaterThanOrEqual(3);
  });
});

describe("board contrast", () => {
  it("pin numbers are at least 4.5:1", () => {
    expect(contrast(PIN_NUMBER_COLORS.text, PIN_NUMBER_COLORS.box)).toBeGreaterThanOrEqual(4.5);
  });
  it.each(Object.keys(PIN_COLORS) as (keyof typeof PIN_COLORS)[])("pin %s label is at least 4.5:1", (pin) => {
    expect(contrast(PIN_TEXT_COLORS[pin], PIN_COLORS[pin])).toBeGreaterThanOrEqual(4.5);
  });
});

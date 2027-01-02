import { PICO_PINS, picoRows } from "./generatedPins.ts";
import type { BoardConfig } from "./Renderer";

/**
 * Shared board art wiring for the Raspberry Pi "Pico family" — Pico 1,
 * Pico W and Pico 2.
 *
 * All three carry the same 40-pin castellated header with the same GP
 * numbering and the same physical dimensions, so the label overlay
 * geometry and the pin tables are identical. UI-9 hoists them here
 * instead of keeping a third verbatim copy alongside the new Pico 2
 * board: a pinout fix now lands on every Pico-family board at once.
 *
 * The exported arrays/objects are shared *by reference*. `BoardConfig`
 * is consumed read-only by `BoardRenderer` (it only maps over the pin
 * tables), and module-level identity keeps the renderer's `useMemo` on
 * `config` stable across re-renders — copying them per board would
 * defeat both.
 */

/**
 * Light up the onboard LED in the board SVG.
 *
 * Every Pico-family SVG in `assets/` draws the LED as the single
 * `circle.cls-20` at the same coordinates, so one transform covers all
 * of them: three translucent halo circles behind it plus a stack of
 * drop-shadows on the LED itself.
 */
export function picoLedTransform(svg: string): string {
  const glowCircles =
    '<circle cx="251.98" cy="119.74" r="25" fill="rgba(0,255,68,0.12)" />' +
    '<circle cx="251.98" cy="119.74" r="16" fill="rgba(0,255,68,0.25)" />' +
    '<circle cx="251.98" cy="119.74" r="10" fill="rgba(0,255,68,0.5)" />';
  const ledGlow =
    "fill:#66ff99;filter:drop-shadow(0 0 8px rgba(0,255,68,1)) drop-shadow(0 0 18px rgba(0,255,68,0.9)) drop-shadow(0 0 35px rgba(0,255,68,0.6)) drop-shadow(0 0 60px rgba(0,255,68,0.3))";
  return svg.replace(
    '<circle class="cls-20"',
    `${glowCircles}<circle class="cls-20" style="${ledGlow}" r="7"`,
  );
}

/** Label-overlay geometry for the 40-pin Pico-family header. */
export const PICO_PIN_LAYOUT: BoardConfig["pinLayout"] = {
  viewBox: "0 0 720 1000",
  ...picoRows,
  left: { x: 4, width: 156 },
  right: { x: 560, width: 156 },
  fontSize: 25,
  labelHeight: 36,
  showPinNumbers: true,
};

/**
 * Bottom-edge SWD pad row. Pico 1 and Pico 2 expose it; the Pico W
 * routes SWD internally (between the RP2040 and the CYW43439) with no
 * board-edge pads, so it omits this.
 */
const PICO_DEBUG_PAD_LAYOUT = {
  y: 974,
  startX: 313.4,
  spacing: PICO_PIN_LAYOUT.spacing,
  width: 96,
  fontSize: PICO_PIN_LAYOUT.fontSize,
  vertical: true,
} as const;

/** The BOOTSEL button, at the same place on each board. */
export const PICO_BUTTONS: BoardConfig["buttons"] = [{ action: "bootsel", box: [268, 212, 56, 74] }];

/** Pin layout of the boards with SWD pads; their drawings share the view box. */
export const PICO_DEBUG_PIN_LAYOUT: BoardConfig["pinLayout"] = {
  ...PICO_PIN_LAYOUT,
  viewBox: "0 0 720 1072",
  bottom: PICO_DEBUG_PAD_LAYOUT,
};

export const { leftPins: PICO_LEFT_PINS, rightPins: PICO_RIGHT_PINS, bottomPins: PICO_DEBUG_PINS } = PICO_PINS;

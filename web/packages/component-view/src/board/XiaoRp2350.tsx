import ch32Svg from "./assets/board-xiao-ch32x035.svg?raw";
import { XIAO_CH32_PINS, XIAO_2350_PINS } from "./pinTables";
import type { BoardInput } from "./pinInput";
import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import type { GpioState } from "./pinState";
import xiaoRp2350SvgRaw from "./assets/board-xiao-rp2350.svg?raw";

interface XiaoRp2350BoardProps {
  ch32?: boolean;
  ledOn: boolean | undefined;
  /** UI-6: real-time GPIO output snapshot (optional; overlay disabled when undefined). */
  gpio?: GpioState;
  input?: BoardInput;
}

/**
 * Light the yellow GP25 user LED in the board SVG.
 *
 * The LED is the single `circle.xiao-user-led` in
 * `board-xiao-rp2350.svg`; the halo circles are injected in front of it
 * so they sit behind the die itself in paint order.
 */
function xiaoUserLedTransform(svg: string): string {
  const ledGlow =
    "fill:#ffe680;filter:drop-shadow(0 0 4px rgba(255,210,58,1)) drop-shadow(0 0 9px rgba(255,210,58,0.9)) drop-shadow(0 0 18px rgba(255,210,58,0.5))";
  return svg.replace(
    /<circle class="xiao-user-led" (cx="[^"]+" cy="[^"]+")/,
    (led, at) => [[12, 0.12], [8, 0.25], [5, 0.5]]
      .map(([r, alpha]) => `<circle ${at} r="${r}" fill="rgba(255,210,58,${alpha})" />`)
      .join("") + led.replace("<circle", `<circle style="${ledGlow}"`),
  );
}

/**
 * Seeed Studio XIAO RP2350 board art.
 *
 * UI-10: before this the board profile could not load or run firmware,
 * so it was hidden from the picker and `BoardArt` routed it to `null`.
 * With `XiaoRp2350` delegating to `Rp2350System`, the board needs
 * a picture of its own.
 *
 * It is *not* a re-skin of the XIAO RP2040:
 *
 * - **Pinout.** The 14-pin XIAO header is physically identical and ten
 *   of the eleven D-pins keep their GPIO numbers, but D3 is GPIO5 on
 *   the RP2350 (digital only) where the RP2040 has GPIO29/ADC3 — the
 *   RP2350's ADC only reaches GPIO26-29. The table below mirrors
 *   `XiaoRp2350Meta::PIN_MAP` (board/xiao-rp2350/src/lib.rs:47).
 * - **LEDs.** The RP2040 board breaks out three discrete R/G/B dies
 *   (hence its RGB channel readout); the RP2350 has one yellow user LED
 *   on GP25 (active-low) plus a serial WS2812 on GP22 that no on/off
 *   triple can describe. So this board takes the plain `ledOn` path and
 *   labels it accordingly, matching `XiaoRp2350::led_states`
 *   returning `LedStates::Single`.
 *
 * Note the RP2350 exposes 48 GPIOs but only GP0-GP28 reach the header,
 * so the hi bank of the snapshot never lights a label here.
 */
const XIAO_RP2350_CONFIG: BoardConfig = {
  svgRaw: xiaoRp2350SvgRaw,
  artId: "xiao-rp2350",
  usbBox: [200, 1, 100, 96],
  resetBox: [134, 229, 40, 28],
  buttons: [{ action: "bootsel", box: [226, 229, 40, 28] }],
  ledLabel: "User LED (GP25)",
  ledSvgTransform: xiaoUserLedTransform,
  pinLayout: {
    viewBox: "0 0 400 268",
    startY: 58,
    spacing: 28.75,
    left: { x: 3, width: 92 },
    right: { x: 305, width: 92 },
    fontSize: 16,
    labelHeight: 23,
    showPinNumbers: false,
  },
  // Physical pins 1-7 (XiaoRp2350Meta::PIN_MAP entries 1..7).
  leftPins: XIAO_2350_PINS.leftPins,
  // Physical pins 14-8, top to bottom down the right edge.
  rightPins: XIAO_2350_PINS.rightPins,
  bottomPins: [],
  // The two XIAO boards share a silhouette, so the footer names the
  // board outright rather than relying on the silkscreen being legible
  // at sidebar size.
  boardBadge: <div className="board-badge">Seeed Studio XIAO RP2350</div>,
};

const CH32_CONFIG: BoardConfig = {
  ...XIAO_RP2350_CONFIG,
  ...XIAO_CH32_PINS,
  artId: "xiao-ch32x035",
  resetBox: undefined,
  buttons: [{ action: "R", box: [134, 229, 40, 28] }, { action: "B", box: [226, 229, 40, 28] }],
  svgRaw: ch32Svg,
  ledLabel: "User LED (PA4)",
  ledSvgTransform: svg => svg.replace('class="xiao-user-led"',
    'class="xiao-user-led" style="fill:#60ff88;filter:drop-shadow(0 0 6px #37ff65)"'),
  boardBadge: <div className="board-badge">Seeed Studio XIAO CH32X035</div>,
};

export function XiaoRp2350Board({ ch32, ledOn, gpio, input }: XiaoRp2350BoardProps) {
  return (
    <BoardRenderer ledOn={ledOn} config={ch32 ? CH32_CONFIG : XIAO_RP2350_CONFIG} gpio={gpio} input={input} />
  );
}

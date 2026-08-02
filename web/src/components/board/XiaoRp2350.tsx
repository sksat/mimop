import type { BoardConfig } from "./Renderer";
import { BoardRenderer } from "./Renderer";
import type { GpioSnapshot } from "../../worker/protocol";
import xiaoRp2350SvgRaw from "../../assets/board-xiao-rp2350.svg?raw";

interface XiaoRp2350BoardProps {
  ledOn: boolean | undefined;
  /** UI-6: real-time GPIO output snapshot (optional; overlay disabled when undefined). */
  gpio?: GpioSnapshot;
}

/**
 * Light the yellow GP25 user LED in the board SVG.
 *
 * The LED is the single `circle.xiao-user-led` in
 * `board-xiao-rp2350.svg`; the halo circles are injected in front of it
 * so they sit behind the die itself in paint order.
 */
function xiaoUserLedTransform(svg: string): string {
  const glowCircles =
    '<circle cx="130" cy="228" r="12" fill="rgba(255,210,58,0.12)" />' +
    '<circle cx="130" cy="228" r="8" fill="rgba(255,210,58,0.25)" />' +
    '<circle cx="130" cy="228" r="5" fill="rgba(255,210,58,0.5)" />';
  const ledGlow =
    "fill:#ffe680;filter:drop-shadow(0 0 4px rgba(255,210,58,1)) drop-shadow(0 0 9px rgba(255,210,58,0.9)) drop-shadow(0 0 18px rgba(255,210,58,0.5))";
  return svg.replace(
    '<circle class="xiao-user-led"',
    `${glowCircles}<circle class="xiao-user-led" style="${ledGlow}"`,
  );
}

/**
 * Seeeduino XIAO RP2350 board art.
 *
 * UI-10: before this the board profile could not load or run firmware,
 * so it was hidden from the picker and `BoardArt` routed it to `null`.
 * With `XiaoRp2350System` delegating to `Rp2350System`, the board needs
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
 *   labels it accordingly, matching `XiaoRp2350System::led_states`
 *   returning `LedStates::Single`.
 *
 * Note the RP2350 exposes 48 GPIOs but only GP0-GP28 reach the header,
 * so the hi bank of the snapshot never lights a label here.
 */
const XIAO_RP2350_CONFIG: BoardConfig = {
  svgRaw: xiaoRp2350SvgRaw,
  artId: "xiao-rp2350",
  ledLabel: "User LED (GP25)",
  ledSvgTransform: xiaoUserLedTransform,
  pinLayout: {
    viewBox: "0 0 400 260",
    startY: 50,
    spacing: 26,
    left: { x: 6, width: 72 },
    right: { x: 322, width: 72 },
    fontSize: 9,
    labelHeight: 16,
    showPinNumbers: false,
  },
  // Physical pins 1-7 (XiaoRp2350Meta::PIN_MAP entries 1..7).
  leftPins: [
    { pin: 1, label: "D0/A0", color: "adc", gpio: 26 },
    { pin: 2, label: "D1/A1", color: "adc", gpio: 27 },
    { pin: 3, label: "D2/A2", color: "adc", gpio: 28 },
    { pin: 4, label: "D3", color: "gpio", gpio: 5 },
    { pin: 5, label: "D4/SDA", color: "i2c", gpio: 6 },
    { pin: 6, label: "D5/SCL", color: "i2c", gpio: 7 },
    { pin: 7, label: "D6/TX", color: "uart", gpio: 0 },
  ],
  // Physical pins 14-8, top to bottom down the right edge.
  rightPins: [
    { pin: 14, label: "5V", color: "pwr" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 12, label: "3V3", color: "pwr" },
    { pin: 11, label: "D10/MOSI", color: "spi", gpio: 3 },
    { pin: 10, label: "D9/MISO", color: "spi", gpio: 4 },
    { pin: 9, label: "D8/SCK", color: "spi", gpio: 2 },
    { pin: 8, label: "D7/RX", color: "uart", gpio: 1 },
  ],
  bottomPins: [],
  // The two XIAO boards share a silhouette, so the footer names the
  // board outright rather than relying on the silkscreen being legible
  // at sidebar size.
  boardBadge: <div className="board-badge">Seeeduino XIAO RP2350</div>,
};

export function XiaoRp2350Board({ ledOn, gpio }: XiaoRp2350BoardProps) {
  return (
    <BoardRenderer ledOn={ledOn} config={XIAO_RP2350_CONFIG} gpio={gpio} />
  );
}

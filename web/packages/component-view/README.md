# @sksat/mimop-component-view

This private React package draws mimop's boards and external components. A component here can be a complete microcontroller board, a display, a joystick, a push button or an LED. It ships as TypeScript and SVG source for the Vite workspace. The host supplies React and React DOM for rendering and portals.

Run `pnpm demo` from `web/` to try the gallery. It works without firmware or a running emulator.

## Example

```tsx
import { Board, Led } from "@sksat/mimop-component-view";
import "@sksat/mimop-component-view/component-view.css";

export function Example() {
  return <>
    <Board id="pico" state={{ ledOn: true }} input={{
      enabled: true,
      pins: new Set([2]),
      onPin: (pin, label) => console.log(pin, label),
    }} />
    <Led name="Power" on />
  </>;
}
```

Give the board a container with a width. Use `boards` for IDs and display names and `<BoardPicture id="pico" />` for a thumbnail. Pico W is available as a drawing even though the app has no emulator profile for it.

## State and input

- `BoardState` accepts `ledOn` for a single indicator, `ledMask` for independent indicators (bit zero is the first) and `ledRgb` with boolean `r`, `g` and `b` channels. The board chooses which indicators to draw.
- `gpio` holds `pinCount`, `outputLo` and `outputEnableLo`. Use `outputHi` and `outputEnableHi` for pins 32–63. A pin lights up when both corresponding bits are set.
- Pass `state.displayOn` to `<Display ref={canvas} on={state.displayOn} />`. The ref points to a 240 × 240 ST7789 canvas. Draw frames directly into it. Changing power keeps the canvas mounted.
- `BoardInput.enabled` gates interaction. Supply `onPin(number, label, anchor)` and optionally restrict digital inputs with `pins`. The anchor is the SVG group for the clicked pin. `analogPins` identifies analog inputs. `analogByPin` maps pins to millivolts and `driven` maps pins to `"high"` or `"low"`.
- List supported names in `buttons` and handle `onButton(name, pressed)` for both press and release. Reset uses `onReset()`. USB uses `usbCable` and `onUsbCable(plugged)`. A Nucleo Ethernet jack takes link status and an `open` callback through the board's `jack` prop.
- `Joystick` and `PushButton` take a `name` and `onChange(direction, pressed, source)`. Directions are `up`, `down`, `left`, `right`, `press` or the button's `pin`. Use the source to distinguish simultaneous presses. Pass a set of active directions as `pressed` for visual feedback.

The app uses `headerPins`, `pinLabel`, `adcChannelGpio` and `adcChannelLabel` for pin lookup.
It passes connection marks through `marks` and draws wires itself. `ViewOptionsSlot` lets
the host place the pinout controls in a separate toolbar.

## Theme

Import the stylesheet once. Override these properties on the document root so portaled controls inherit them too. Defaults live in the `component-defaults` CSS layer.

| Properties | Defaults in order |
| --- | --- |
| `--text`, `--panel`, `--muted` | `#1b1c1f`, `#fff`, `#5a5d63` |
| `--accent`, `--run`, `--line-strong` | `#26282c`, `#157347`, `#7f8288` |
| `--board-shadow` | `drop-shadow(0 4px 8px #0003)` |
| `--font-mono`, `--r` | `monospace`, `4px` |
| `--high`, `--low`, `--drive` | `#c2410c`, `#1d5fa8`, `#9c5400` |
| `--high-fg`, `--low-fg`, `--drive-fg` | `#fff` for each |

Set `--drawing-scale` (default `1`) on a zoomed container to keep touch targets usable.

## Add a board

1. Write tests in `src/board/` for the pin mapping, indicator states and input callbacks. Register the ID and display name in `catalog.ts` and any dedicated button pins in `BOARD_ART_BUTTONS`.
2. Add artwork in `src/board/assets/` or draw it in JSX. Reuse `BoardRenderer` for a board with pin columns. Map physical pins to GPIO numbers and update `boardPins.ts` and `pinLabel.ts` for the header and label lookups.
3. Route the ID in `Board.tsx`. Add a thumbnail in `BoardPicture.tsx` or extend the SVG snapshot cases in `thumbnails.test.tsx` and run `pnpm exec vitest run thumbnails -u` from `web/`.
4. Update the gallery spec and check both themes. Run `pnpm test` and `pnpm exec playwright test component-view.spec.ts`. Keep emulator support, UART counts, input conversion and persistence in the app.

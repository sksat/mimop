# @sksat/mimop-component-view

This React package draws mimop’s microcontroller boards and external components, including LEDs, push buttons, joysticks and ST7789 displays.

Install it in a React app with React and React DOM 19.2.4, the versions used for testing.

```sh
npm install @sksat/mimop-component-view
```

Import the stylesheet once and give the board a container with a width.

```tsx
import { Board } from "@sksat/mimop-component-view";
import "@sksat/mimop-component-view/component-view.css";

export default function Pico() {
  return <div style={{ width: 360 }}><Board id="pico" /></div>;
}
```

## Pins and LEDs

Use `boards` for IDs and names, `BoardPicture` for thumbnails, and `headerPins(id)` and `pinLabel(id, gpio)` to look up pins.
This example lights the Pico LED and highlights GP2 as an enabled high output. Select GP2 or GP3 to display its label.

```tsx
import { useState } from "react";
import { Board, type BoardInput, type BoardState } from "@sksat/mimop-component-view";

export default function Pins() {
  const [selected, select] = useState("");
  const state: BoardState = {
    ledOn: true,
    gpio: { pinCount: 30, outputLo: 1 << 2, outputEnableLo: 1 << 2 },
  };
  const input: BoardInput = {
    enabled: true,
    pins: new Set([2, 3]),
    onPin: (_, label) => select(label),
  };
  return <><Board id="pico" state={state} input={input} /><output>{selected}</output></>;
}
```

- `BoardState` accepts `ledOn` for a single indicator, `ledMask` for independent indicators (bit zero is the first) and `ledRgb` with boolean `r`, `g` and `b` channels. The board chooses which indicators to draw.
- `gpio` holds `pinCount`, `outputLo` and `outputEnableLo`. Use `outputHi` and `outputEnableHi` for pins 32–63. A pin lights up when both corresponding bits are set.
- `BoardInput.enabled` gates interaction. Supply `onPin(number, label, anchor)` and optionally restrict digital inputs with `pins`. The anchor is the SVG group for the clicked pin. `analogPins` identifies analog inputs. `analogByPin` maps pins to millivolts and `driven` maps pins to `"high"` or `"low"`.

## Onboard buttons

Press B1 to light the first two LEDs. Releasing the button turns them off.

```tsx
import { useState } from "react";
import { Board } from "@sksat/mimop-component-view";

export default function Buttons() {
  const [down, setDown] = useState(false);
  return <Board id="nrf52840-dk" state={{ ledMask: down ? 3 : 0 }} input={{
    enabled: true, buttons: ["B1"],
    onButton: (name, pressed) => { if (name === "B1") setDown(pressed); },
  }} />;
}
```

- List supported names in `buttons` and handle `onButton(name, pressed)` for both press and release. Reset uses `onReset()`. USB uses `usbCable` and `onUsbCable(plugged)`. A Nucleo Ethernet jack takes link status and an `open` callback through the board's `jack` prop.

## External components

```tsx
import { useRef, useState } from "react";
import { Display, Joystick, Led, PushButton } from "@sksat/mimop-component-view";

export default function Controls() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [on, setOn] = useState(false);
  return <>
    <Display ref={canvas} on={on} />
    <Joystick name="Stick" onChange={(direction, pressed) => console.log(direction, pressed)} />
    <PushButton name="Power" onChange={(_, pressed) => setOn(pressed)} />
    <Led name="Power" on={on} />
  </>;
}
```

- Pass `state.displayOn` to `<Display ref={canvas} on={state.displayOn} />`. The ref points to a 240 × 240 ST7789 canvas. Draw frames directly into it. Changing power keeps the canvas mounted.
- `Joystick` and `PushButton` take a `name` and `onChange(direction, pressed, source)`. Directions are `up`, `down`, `left`, `right`, `press` or the button's `pin`. Use the source to distinguish simultaneous presses. Pass a set of active directions as `pressed` for visual feedback.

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

## Custom boards

`Board` and `BoardPicture` also draw a board that is not in the package. Pass its view as
JSON, checked by `parseBoardView`. mimop sends this JSON for a board with a view file; its
fields are described in [Boards](https://mimop.dev/docs/boards/). For a board without one,
`outline` makes a plain drawing from the pin names.

```tsx
import { Board, BoardPicture, outline, parseBoardView } from "@sksat/mimop-component-view";

const pins = ["GP0", "GP1", "GP2"].map((name, gpio) => (
  { name, gpio, port: "GPIO", aliases: [], kind: "gpio" as const }
));

export default function Custom({ json }: { json?: unknown }) {
  const view = json ? parseBoardView(json) : outline("My board", pins, 1, ["B1"]);
  return <>
    <Board view={view} state={{ ledMask: 1 }} input={{ enabled: true, pins: new Set([0, 1]) }} />
    <BoardPicture view={view} />
  </>;
}
```

`state` and `input` are the same as for a board of the package. `BoardPicture` takes no input.
An image in the view must be a data URL.

## License

[MPL-2.0](./LICENSE). The Pico family drawings derive from [twisst/Pico-pinout-posters](https://github.com/twisst/Pico-pinout-posters) (CC0 1.0). See [NOTICE.md](./NOTICE.md).

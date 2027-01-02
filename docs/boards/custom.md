# Custom boards

A board that mimop does not include can be defined in a TOML file or in Rust. A TOML file needs
no compilation and covers pins, connectors, LEDs and buttons. Rust supports every MCU and boards
whose parts need their own behaviour.

## Define a board in a TOML file

Copy [board.toml](../../examples/custom-board/board.toml) and change the signal names
and GPIO numbers to match your board. The example connects an active-high LED
to PB3 on an ATmega328P. Run these commands from the repository root with your
own firmware.

```sh
mimop run fw.elf --board ./examples/custom-board/board.toml --timeout 1s
mimop serve fw.elf --board ./examples/custom-board/board.toml
```

In a project, set `type = "./board.toml"` in `[[boards]]`. The path is relative to
`mimop.toml` and must stay inside the project. A Rust scenario can start the
same board with `mimop_cli::Cli::new().emulator("./board.toml")?`. Pass the
same file with `--board` when restoring a saved state. The file contents identify
the wiring, so even a change to a comment invalidates an old state.

The native runner accepts these MCU models. If you specify a clock or package, it
must match the model.

| `identity.mcu` | Package | External clock | Flash in bytes | GPIO numbers |
|---|---|---|---|---|
| `atmega328p` | PDIP28, TQFP32, VQFN32 | 16 MHz | 32768 | PB0–PB7 are 0–7, PC0–PC6 are 8–14 and PD0–PD7 are 15–22. ADC6 and ADC7 of the 32-lead packages are 23 and 24. |
| `rp2040` | QFN56 | 12 MHz | 65536 to 16777216 (2097152) | GP0–GP29 are 0–29. |
| `rp2350` | QFN60 | 12 MHz | 65536 to 16777216 (4194304) | GP0–GP29 are 0–29. |

The flash of an RP2040 or RP2350 board is a separate chip. Its size is a power of two,
and the value in parentheses is used when you leave it out. The chip identifies itself as
a Winbond W25Q. `jedec` chooses another one by the three bytes of its JEDEC ID. The first
byte is the maker, such as `0xc8` for GigaDevice or `0x85` for Puya, and the last byte has
to match the size:

```toml
[electrical]
flash = { bytes = 1_048_576, jedec = [0xc8, 0x40, 0x14] }
```

Save this complete file as `tiny.toml` and run
`mimop run fw.elf --board ./tiny.toml`. It uses the default RP2040 package,
clock and flash size. GP25 drives the LED.

```toml
version = 1

[identity]
id = "tiny"
name = "Tiny RP2040"
mcu = "rp2040"

[electrical]
aliases = { GP25 = ["LED"] }
leds = [{ signal = "LED" }]

[[connectors]]
id = "J1"
side = "left"
at = { x = 2, y = 4 }
pitch = 2.54
pins = ["GP0", "GP1", "GND", "3V3"]

[look]
size = { width = 20, height = 16 }
background = { kind = "outline", color = "#176b50" }
leds = [{ index = 0, color = "#ff8030", shape = "circle", at = { x = 12, y = 8 } }]
```

Choose a unique `identity.id`. The MCU supplies the pin names and GPIO numbers.
List any disconnected pins in `unused = ["GP23"]` under `[electrical]`.
Each key in `[electrical.aliases]` is the primary label. If the board prints
a different name, put the MCU pin first in the list. For example,
`D13 = ["PB5", "SCK"]` on an UNO gives all three names to one signal.
Names consist of letters, digits, `.`, `_`, `+` and `-`. Use exact spelling in the file.
Input names are case insensitive.

List `pins` in physical order. Positions start at 1 and count up. To count
down from 40, set `first = 40` and `reverse = true` on the connector.
Use `unnumbered = true` to hide the numbers. A token can be a rail such as
`GND`, a signal, or several names for the same signal such as `"D13/SCK"`.
Two contacts can refer to the same signal. For example, `"A4"` and `"SDA"`
can appear on different headers. Built-in artwork uses the rail or the last
function in the token for colour. Use a table for extra data, for example
`{ pin = "A4/SDA", color = "adc" }` or a custom `label`.

An entry in `electrical.leds` names a signal. Set `active_low = true` for an active-low LED. The pin must
be an output to light the LED. RP2040 also accepts three active-low channels in
red, green and blue order. On RP boards, `usb.vbus` names the signal that senses VBUS, and a
supply pin such as `{ pin = "VSYS", sense = { signal = "GP29", divider = 3, millivolts = 5000 } }`
connects an ADC pin through a divider. A pin `3V3_EN` switches the chip off when it is low.
On the ATmega328P the serial bridge uses USART0 on PD1 and PD0.

On RP boards, `pixel` describes WS2812 LEDs on the board:
`pixel = { data = "GP16", width = 5, height = 5, order = "rgb" }`. `width` and `height` default to 1 and
`order` to `"grb"`. If a pin switches their supply, name it with `power = "GP11"`: the LEDs are dark while
it is low. Scenarios read the colours with [`s.pixel`](../connecting.md#ws2812-pixels).

Add up to four switches in `electrical.buttons`. Give each one a unique `name`,
a separate `signal`, and a `pressed_low` flag. Set `pull = "none"` and configure
the pull resistor in firmware. Releasing the switch stops driving the pin.
Use a Rust board for external pull resistors, other MCUs or components that
need their own behaviour.

## Define a board in Rust

Implement the `Wiring` trait of its MCU, for example
`mimop_stm32f4::Wiring` for an STM32F411, and register the board with the command line
interface with `Cli::new().board(Panel::ID, Board::<Panel>::new).run()`. The result is your
own mimop command with `--board panel`. The installed mimop binary keeps its own board list.

[The custom board example](../../examples/custom-board/README.md) explains each step, lists the
crate for each MCU and shows how to test firmware on the board.

Run `custom-board run blink.elf --board panel --web`. Without artwork the browser groups the
reported GPIOs by port and draws the LEDs and buttons. To specify the layout, use
[panel.toml](../../examples/custom-board/src/panel.toml) alongside the Rust source.

```rust
Cli::new().board(Panel::ID, Board::<Panel>::new)
    .view(include_str!("panel.toml"))
    .run()
```

## Draw the board

Use the same file format for either kind of board. When Rust supplies the wiring,
omit `[electrical]` and give the MCU and display name in `[identity]`. In `[look]`, set `size = { width = 32, height = 45 }`.
Distances are millimetres from the top left, increasing right and down. Use
`background = { kind = "outline", color = "#176b50" }` or set `kind = "image"`
and supply `data` as a base64 PNG or SVG data URL (up to 349524 base64 characters).
The whole file must fit in 512 KiB. Colours use six hexadecimal digits after #.

| Table | Fields |
| --- | --- |
| `[[connectors]]` | Give each header an `id` and set `side` to `left` or `right`. |
| `pins` | For a vertical row, set the first centre `at` and spacing `pitch` on the connector. For irregular spacing, give each pin its own centre, e.g. `{ pin = "GP0", at = { x = 2, y = 5 } }`. |
| `[[look.leds]]` | Set the zero-based `index`, `color`, `shape` (circle or square) and centre `at`. |
| `[[look.buttons]]` | Set the input `name` or use `RESET`. Supply the top left `at` and `size`. |
| `[[look.connectors]]` | Set `kind` to `usb` or `rj45` for a supported socket. Supply the top left `at` and `size`. |
| `[[look.uarts]]` | Choose a numeric `port` and an optional terminal `label`. |

Projects and links use the registered ID. Connect to a runner with that ID to open them.

Use `custom-board serve blink.elf --board panel` for editing components, running
TypeScript scenarios, opening projects and saving or restoring state. The live
`run --web` session keeps control of the firmware and wiring in the CLI.

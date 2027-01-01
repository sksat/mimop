# Projects

A project is a directory that holds a firmware file, the board it runs on, the
components wired to it and, optionally, a scenario. Its `mimop.toml` describes them:

```toml
format_version = 1
name = "Press a button on GP2"

[[boards]]
id = "main"
type = "pico"
firmware = "fw.elf"

[[components]]
id = "switch"
type = "button"
name = "Press"
pins = { pin = "GP2" }

[scenario]
file = "press.ts"
```

`mimop run` and `mimop check` take the directory or its `mimop.toml`. In the directory
itself, no argument is needed:

```sh
mimop run my-project
cd my-project && mimop check
```

[examples/press](../examples/press/) is this project. Build its firmware from the root
of the repository, then run it:

```sh
arm-none-eabi-gcc -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os \
  -T soc/rp2040/tests/firmware/minimal.ld -I cli/tests/fixtures/scenario \
  cli/tests/fixtures/scenario/_startup.s examples/press/press.c -o examples/press/press.elf
mimop check examples/press --verbose
```

## mimop.toml

| Key | |
|---|---|
| `format_version` | `1` |
| `name` | Name of the project |
| `description`, `source`, `license` | Optional text |

### `[[boards]]`

A project has one board.

| Key | |
|---|---|
| `id` | A name of your choice |
| `type` | The board, as for [`--board`](boards.md) |
| `firmware` | The firmware file |
| `fixed_sys_clock` | `true` keeps the system clock of an RP2040 or RP2350 at 125 or 150 MHz, whatever the firmware selects |
| `load_addr` | Address of a raw binary, such as `0x20000000` |
| `revision`, `package`, `errata` | [Chip revision and errata](../README.md#chip-revisions-and-errata), for example `package = "qfn60"` and `errata = ["RP2350-E2=off"]` |
| `boot` | `"direct"` (default), or `"rom-flash"` or `"rom-usb"` to start through the [boot ROM](debugging.md#boot-roms) that you pass with `--bootrom` |
| `mmio` | `"strict"` (default) or `"lenient"`, see [When a run halts](debugging.md#when-a-run-halts) |
| `usb_peer` | [USB device](connecting.md#usb-devices) for host firmware, such as `"keyboard"` or `"board:device.elf"` |
| `position` | See [positions](#positions) |

### `[[components]]`

| Key | |
|---|---|
| `id` | A unique name |
| `type` | One of the [components](connecting.md#components) |
| `pins` | The pin of each signal, for example `{ scl = "PB8", sda = "PB9" }` |
| `name` | Required for buttons, joysticks and LEDs: up to 16 letters, digits, `_` or `-` |
| `active` | `"low"` or `"high"`, for buttons, joysticks and LEDs |
| `address` | I2C address, such as `0x50` |
| `bus` | Number of the SPI or I2C controller, if the pins allow more than one |
| `width`, `height` | Size of a display or WS2812 matrix in pixels |
| `order` | WS2812 colour order, `"grb"` (default) or `"rgb"` |
| `x_offset`, `y_offset` | First visible column and row in ST7789 memory, both 0 by default |
| `board` | `id` of the board |
| `position` | See [positions](#positions) |

### `[scenario]`

| Key | |
|---|---|
| `file` | A [TypeScript scenario](testing.md#scenarios) |
| `seed` | Seed of its random numbers |

### Positions

`position = { x = 0, y = 0 }` is where the browser client draws the centre of a board or
component, in pixels at 100% zoom. The emulation ignores it.

### Paths and options

Paths are relative to the project and must stay inside it. Options on the
command line take precedence over `mimop.toml`: `--errata` replaces the whole list, and
`--component` adds to the components. `--board` may only repeat the board of the project.
`--load-state` cannot be used in a project directory.

## In the browser

**Project → Sample projects** opens a sample with its board, wiring and scenario. If you have
edited a scenario, you can keep it.
**Project → Save** downloads your current board, firmware, wiring, layout and scenario as a ZIP
file. **Project → Open…** opens it again, and after unpacking, `mimop run` accepts it too.

If you load other firmware, the components and their wiring stay as they are.

Projects that set `mmio`, `boot`, `revision`, `package`, `errata` or `load_addr` run only on the command
line.

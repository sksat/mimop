# Projects

A project is a directory that holds a firmware file, the board it runs on, the
components wired to it and, optionally, a scenario. It can also hold
[several boards](#several-boards) that are wired together. Its `mimop.toml` describes them:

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

One entry for each board.

| Key | |
|---|---|
| `id` | A name of your choice. With several boards, without a dot |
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
| `board` | `id` of the board. Required in a project with several boards |
| `position` | See [positions](#positions) |

### `[[wires]]`

| Key | |
|---|---|
| `connect` | The pins that the wire connects, each as `board.pin`, for example `["a.GP2", "b.D2"]`. They may be on one board |

### `[[cables]]`

| Key | |
|---|---|
| `ethernet` | The `id` of each board on an Ethernet network, for example `["a", "b"]` |
| `latency` | The time in which the switch forwards a frame. Default `"10us"` |
| `jitter` | Each frame takes up to this much longer. Default none |
| `seed` | Seed of the jitter. Default `0` |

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

## Several boards

Each `[[boards]]` entry has its own firmware and components. `[[wires]]` connects their
pins and `[[cables]]` their Ethernet connectors. This Pico and Arduino UNO have a wire in each direction:

```toml
format_version = 1
name = "Round trips"

[[boards]]
id = "pico"
type = "pico"
firmware = "ping.elf"

[[boards]]
id = "uno"
type = "arduino-uno"
firmware = "echo.hex"

[[wires]]
connect = ["pico.GP2", "uno.D2"]

[[wires]]
connect = ["uno.D8", "pico.GP3"]
```

`mimop run` prints UART0 of every board, each line with the `id` of the board:

```console
$ mimop run --timeout 3ms
pico: 10 round trips
```

The boards start together and share one virtual time. An instruction that changes a pin does so
at its end, and the other boards see the new level at their next instruction. If two
outputs drive a wire to different levels, `mimop run` prints a warning with the time, and the
wire is low.

| | |
|---|---|
| End of the run | After 10 ms, or after `--timeout` as a time such as `200ms`. A board that halts ends the run with status 1 |
| Options | `--timeout`, `--verbose`, `--mmio`, `--op-limits` and `--fault-policy`. They hold for all boards |
| Not supported yet with several boards or `[[wires]]` | Scenarios, `mimop check`, saved states, debuggers, `--web` and `mimop serve` |
| Wires | Digital levels of outputs. On the RP2040 and RP2350, also pull resistors and the UART in both directions. Other MCUs do not receive a UART over a wire yet, and no MCU SPI or I2C |
| Ethernet | The boards are connected through a switch: a frame reaches the other boards after it has been sent completely, `latency` and `jitter` have passed, and earlier frames are out of the way. Frames from one board stay in order |

### Examples

[examples/uart-ping-pong](../examples/uart-ping-pong/) has two Picos that talk over UART1. Build
it from the root of the repository, then run it:

```sh
for name in ping pong; do
  arm-none-eabi-gcc -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os \
    -T soc/rp2040/tests/firmware/minimal.ld -I cli/tests/fixtures/scenario \
    cli/tests/fixtures/scenario/_startup.s examples/uart-ping-pong/$name.c \
    -o examples/uart-ping-pong/uart-$name.elf
done
mimop run examples/uart-ping-pong --timeout 510ms
```

```text
pong: ping 001
ping: pong 001
pong: ping 002
ping: pong 002
```

[examples/ethernet-ping-pong](../examples/ethernet-ping-pong/) has two Nucleo-H743ZI2 boards that
exchange UDP packets:

```sh
gcc="arm-none-eabi-gcc -mcpu=cortex-m7 -mthumb -nostdlib -ffreestanding -Os"
firmware=board/nucleo-h743zi2/tests/firmware
$gcc -T $firmware/h743.ld -DREPEAT $firmware/eth_ping.c -o examples/ethernet-ping-pong/eth-ping.elf
$gcc -T $firmware/h743.ld -DANSWER $firmware/eth_ping.c -o examples/ethernet-ping-pong/eth-pong.elf
mimop run examples/ethernet-ping-pong --timeout 1200ms
```

In Rust, `mimop::network::Network` runs the same boards, wires and cables.

## In the browser

**Project → Sample projects** opens a sample with its board, wiring and scenario. If you have
edited a scenario, you can keep it.
**Project → Save…** saves your current board, firmware, wiring, layout and scenario as a ZIP
file. **Project → Open…** opens it again, and after unpacking, `mimop run` accepts it too.

If you load other firmware, the components and their wiring stay as they are.

A project with several boards shows them side by side, with the wires and network cables between
them and a terminal for each board. **Run**, **Pause**, **Step** and **Reset** act on all boards.
**UART ping-pong** and **Ethernet ping-pong** under **Sample projects** are the two
[examples](#examples) above. To open such a project of your own, pack `mimop.toml` and the
firmware of all boards into a ZIP file.

![Two Picos exchange messages over UART wires, then two Nucleo boards exchange UDP packets over an Ethernet cable](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/boards.gif)

The browser does not yet change or save a project with several boards, or show their CPU and memory.
Projects that set `mmio`, `boot`, `revision`, `package`, `errata` or `load_addr` run only on the
command line.

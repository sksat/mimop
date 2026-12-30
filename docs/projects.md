# Projects

A project directory keeps firmware, board settings, wiring and an optional
TypeScript scenario together. Put `mimop.toml` beside your firmware.

```toml
format_version = 1
name = "Blink"

[[boards]]
id = "main"
type = "pico"
firmware = "blink.elf"
```

Run `mimop run` or `mimop check` in that directory. From elsewhere, pass
the directory or its `mimop.toml`. Passing a firmware file runs it directly.

| Location | Keys |
| --- | --- |
| Top level | Required `format_version = 1` and `name`. Optional text `description`, `source`, `license`. |
| `[[boards]]` | Exactly one. Give it an `id`, `type` (the `--board` value) and `firmware` path. |
| Board options | Integer `load_addr` for raw binaries, `revision`, `errata` (e.g. `["RP2350-E2=off"]`), `boot` (`direct` or `rom-flash`), `mmio` (`strict` or `lenient`). |
| `[[components]]` | Unique `id`, `type` and `pins` (e.g. `{ pin = "GP2" }`). Optional `board` selects the board by id. |
| Component options | As supported by `--component`, use integers for `address`, `bus` (instance number), `width`, `height`. Controls require a unique `name` and accept `active` (`low` or `high`). |
| `[scenario]` | Required `file` path and optional integer `seed`. |
| Board and component positions | Optional `position = { x = 0, y = 0 }` gives the centre in CSS pixels at 100% zoom. Only differences matter. |
| `[view]` | Set `show = "components"` to start with the board and wires hidden. |

Execution ignores positions and the view. Use relative paths within the directory. Avoid `..` and links outside it.
Supply the ROM separately with `--bootrom FILE` for `rom-flash`.

Command-line values replace project settings, including the whole errata
list. CLI paths use the working directory. Each `--component` adds a component.
An explicit `--board` must match. Use `--load-state` from outside a project directory.

## Try the [button example](../examples/press/mimop.toml)

From the repository root, build the Pico fixture and check the LED and UART.

```sh
arm-none-eabi-gcc -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os \
  -T soc/rp2040/tests/firmware/minimal.ld cli/tests/fixtures/scenario/_startup.s \
  cli/tests/fixtures/scenario/s1.c -o examples/press/s1.elf
mimop check examples/press --verbose
```

## Browser samples

After building the samples, run a project with `mimop run web/samples/dma-cpu-gamepico`. For firmware shared by several boards, use the board directory, e.g. `web/samples/rp2040-blink/pico`.

In the browser, select the project's board first. Use **Firmware → Open file**
for a sample's `mimop.toml` or a saved ZIP. A bare manifest uses the matching
firmware in the catalogue. A ZIP contains its own firmware.

Drag the board or a component to move it. **Reset layout** restores the
project's arrangement. Share links keep your moves. Pause and choose
**Firmware → Save project** to download the current arrangement, firmware
and any scenario draft. Unzip it to run it with the CLI.

The browser uses its current boot and MMIO settings. Projects that specify
MMIO, ROM boot, revision, errata or a load address need the CLI.

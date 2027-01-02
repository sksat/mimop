# Browser client

The browser client is at <https://mimop.dev>. It needs no installation or account.
The emulator runs inside the page as WebAssembly, and the firmware you open is not
uploaded. To run the emulator natively behind the same client, see
[`mimop serve`](#mimop-serve).

mimop.dev counts page views with Cloudflare Web Analytics. The address it records leaves
out everything after `?` and `#`, so the content of a shared link is not included.

## Run firmware

Choose a board under **Board**. Then open an ELF file under **Firmware**, or drop the
file on the page. The Arduino UNO and Nano also take Intel HEX, the boards with an RP2040 or RP2350
also UF2. The same menu lists the samples for the board. **Project** has
[sample projects](projects.md#in-the-browser), which bring their own board, components and wiring.

| Control | |
|---|---|
| **Run**, **Pause** | Start and pause the emulator |
| **Step** | Execute one step while paused |
| **Reset** | Restart the firmware from the beginning |
| Speed | The target, from `0.1x` to `Max`. While running, the speed actually reached appears beside it |

Opening other firmware or another project stops the current run. Firmware keeps the
components and their wiring; a project replaces them. A project can also hold
[several boards](projects.md#several-boards) that are connected to each other.

## Board

The board shows its LEDs and responds to clicks:

- **Buttons** such as B1 on a Nucleo stay pressed as long as you hold them.
  **RESET** (**RUN** on the Pico) resets the chip.
- **Pins** open a panel. Switch the pin between high and low, and select
  **Release** to stop driving it. ADC inputs also have a slider for the voltage.
  The panel also lists the functions of the pin and marks the one that firmware
  selected.
- **USB and Ethernet connectors** open a panel to plug in a virtual cable. For
  Ethernet it also lists the frames and saves them as a pcap file.

Pins and buttons also work before the firmware starts.

Drag the background to move the view and use the wheel to zoom. With the board
focused, the arrow keys, `+`, `-` and `0` (fit) do the same.

### BOOTSEL mode

**BOOTSEL mode** below a Raspberry Pi Pico, Pico 2, XIAO RP2040 or XIAO RP2350 resets the chip
while BOOTSEL is held. The board then shows the USB drive `RPI-RP2` or `RP2350`, as it does on a PC.
Drop a UF2 file on the page to write it to flash; the board restarts into the new firmware.
Firmware can enter the mode too, with `reset_usb_boot()` of the Pico SDK.

Without BOOTSEL mode, a UF2 file that you open or drop is loaded like an ELF file, into a new board.
In BOOTSEL mode the flash keeps what the file does not overwrite, such as saved settings.

## Components

**Add component** connects a button, an LED, a joystick, a display or a memory chip.
Choose the component and its pins; the wires then appear on the board. The
choice depends on the MCU, see
[SPI and I2C components](connecting.md#spi-and-i2c-components). Adding, changing or
removing a component restarts the firmware.

Drag a component to arrange it, or focus it and press Shift with an arrow key.
**Reset layout** restores the original positions. A joystick shows the keys that
operate it.

Click a component, or press Enter on its name, to see its properties: its state, settings and
pins, and the `--component` option that connects the same component with `mimop run`. While the
firmware is paused, **Edit** changes the settings and the pins, and **Remove** takes the
component off the board.

## Tools

| Tab | Shows |
|---|---|
| **CPU** | Registers, and the emulator's own performance counters |
| **Memory** | What the firmware places in flash and RAM, with the program counter and the stack pointer |
| **Peripherals** | DMA channels and PIO state machines of the RP2040 and RP2350 |
| **Scenario** | An editor for [TypeScript scenarios](testing.md#scenarios), with examples for the board |

The terminal has one tab for each UART, and for USB, RTT and defmt if the
firmware uses them. It interprets escape sequences, so shells and full-screen programs work.
**Hex** shows the bytes instead of text. To send a whole line, with the line ending
of your choice, use the ↵ button.

A scenario always starts from reset. While it runs, the terminal and the
pins do not accept input. Click a location such as `scenario.ts:12:3` in the
result to go to that line.

## Repeat what you did by hand

**Recorded inputs** lists every input since the firmware was loaded: pins,
voltages, buttons, UART bytes and cables. Pause to export it:

- **Open as scenario** turns the list into a TypeScript scenario that makes the
  same inputs at the same times.
- **Save .toml…** saves a file for `mimop run --input`. The first lines of the
  file contain the complete command.

## Save and share

| To keep | Use |
|---|---|
| Firmware, wiring, layout and scenario | [**Project → Save…**](projects.md#in-the-browser), which saves a ZIP file |
| The state at this moment, including RAM and flash | **Share → Save snapshot…**. Open the file again under **Firmware**, or with `mimop run --load-state` |
| The project as it is now, in this browser | A bookmark. The address follows what you change |
| A link for someone else | **Share → Copy link**, or the address |

Saving asks for a name. Chromium-based browsers also ask for the folder; other browsers put the file
into their download folder.

The address names a sample project that you have not changed, such as `?project=press`. After a change
it contains what a link contains, without a snapshot. A reload opens the project again,
at the start of the firmware.

A link contains the board, the firmware, the components with their layout, the analog inputs, the
seed of the scenario and the speed. The scenario and a snapshot are optional. Opening a link does not run anything. Everything is
in the part of the URL after `#`, which browsers do not send to the server;
whoever has the link can read it.

Your own ELF has to fit in the link, which leaves room for about 24 KiB of compressed
data. If it does not fit, the address leaves the firmware out and asks for the file
when it is opened. To someone else, send the project file instead.

## Settings

Under **Boot & MMIO**:

- **MMIO policy** decides what happens when the firmware accesses the registers of a
  peripheral that is not emulated. With **Strict**, the default, the emulator stops. With
  **Lenient**, the registers act as plain storage.
- **Boot mode** decides how RP2040 and RP2350 firmware starts. **Direct ELF** starts the
  firmware itself. **Boot ROM → flash** first runs the code that is built into the chip, from
  an image that you supply. See [Boot ROMs](debugging.md#boot-roms).

GDB, probe-rs and waveform files need the command line.

## mimop serve

`mimop serve` opens the browser client with the emulator running natively, which is
faster than in the page.

```sh
mimop serve                         # an empty board
mimop serve fw.elf --board pico
mimop serve ./my-project
```

Open the URL printed on stderr, load firmware if the board is empty, and press **Run**.
Ctrl-C stops the server. The samples are only at mimop.dev. Projects with a scenario, a
load address, a chip revision, errata or a boot ROM are not supported here.

## Watch a run in the browser

`--web` shows a run that you start on the command line:

```sh
mimop run fw.elf --board pico --web --record-input inputs.json
```

It starts at once, in real time, and continues until Ctrl-C. `--speed max` runs as
fast as possible, and `--timeout 10s` ends the run after 10 s of virtual time. Add
`--rtt` to see RTT and defmt output. `--web` cannot be combined with GDB, BMP,
semihosting or a scenario.

## Several tabs, and access from other machines

This applies to `serve` and `--web`. The first tab controls the board, and others can
watch. **Take control** moves the control to another tab and releases the
buttons and pins that were held.

Whoever has the printed URL can control the board, so keep it private. The server
listens on 127.0.0.1, on a free port. To choose the address, use
`mimop serve --listen 127.0.0.1:8080` or `mimop run --web=127.0.0.1:8080`.
The connection is not encrypted. For access from another machine, forward
the same port through SSH.

## Build the client

An installed `mimop` contains the client. In a checkout, build it before the binary
([requirements](../web/README.md#develop)):

```sh
./web/bindings/build-wasm.sh
(cd web && pnpm install --frozen-lockfile && pnpm build)
python3 scripts/stage-web.py
cargo install --path cli --locked
```

Alternatively, pass `--web-root web/dist` to an existing binary.

# Connect to the outside

How to connect the emulated board to other programs, to components and to a network.
To operate the board in a browser, see [Browser client](browser.md).

## UART

`--uart PORT=ENDPOINT` connects a UART to another program. Repeat it for more
ports.

```sh
mimop run fw.elf --uart 0=pty:/tmp/board
python -m serial.tools.miniterm /tmp/board 115200    # in another terminal
```

| Endpoint | Use |
|---|---|
| `pty`, `pty:LINK` | A pseudo-terminal, opened like a serial device. `LINK` becomes a symlink to it. Not on Windows. |
| `tcp:PORT` | Listens on 127.0.0.1. Port 0 picks a free one and prints it. |
| `file:PATH` | Stores the output. The only endpoint that `mimop check` accepts. |

The firmware starts when the other side has connected, so nothing is lost. Add
`,nowait` to start at once. The run then keeps to real time (`--speed` changes
that) and lasts until Ctrl-C or `--timeout`.

To repeat a session without the other program, record it:

```sh
mimop run fw.elf --uart 0=pty:/tmp/board --record-input rec.toml
mimop run fw.elf --input rec.toml --timeout 250000tick    # use the value printed by the first run
```

- The baud rate set on the other side does not matter. Bytes arrive at the rate
  the firmware has configured.
- A program may disconnect and come back; output in between is dropped. A TCP
  client that closes only its sending side counts as disconnected.
- If mimop is killed, `LINK` stays behind until the next run replaces it. Stop a
  program that keeps retrying first: the old link can come to name another
  terminal.

## Components

`--component` connects a part to the pins of the board. Repeat it for more parts.

```sh
mimop run fw.elf --board nucleo-f411re \
    --component w25q16,sck=PA5,miso=PA6,mosi=PA7,cs=PB6 \
    --component 24c02@0x50,scl=PB8,sda=PB9 \
    --component button,pin=PA8,name=A
```

| Component | Description | Pins |
|---|---|---|
| `button` | Push button | `pin` |
| `joystick` | Four directions and a press | `up`, `down`, `left`, `right`, `press` |
| `led` | LED | `pin` |
| `st7789` | Colour display, 240×240 | `sck`, `mosi`, `dc`, `cs`, `rst`, `bl` |
| `w25q16` | SPI flash, 2 MiB | `sck`, `mosi`, `miso`, `cs` |
| `24c01`, `24c02`, `24c32`, `24c64`, `24c128`, `24c256` | I2C EEPROM, 128 bytes to 32 KiB | `scl`, `sda` |
| `spi-loopback`, `spi-echo`, `spi-regs` | Test devices for an SPI driver: MOSI connected to MISO, an echo that lags one byte, a register file | `sck`, `mosi`, `miso` and optionally `cs` |

Up to eight SPI and I2C components and up to eight buttons, joysticks and LEDs can be
connected. In a [project](projects.md), the same components are listed in `mimop.toml`. The
[browser client](browser.md#components) shows them with their wires.

### Buttons, joysticks and LEDs

These work on every board. Each needs a `name` of up to 16 letters, digits, `_` or `-`.
A button or joystick connects its pin to ground while it is pressed. With `active=high` it
connects the pin to the supply instead. It does not drive the pin when released, so the
firmware has to enable a pull resistor. An LED lights when its pin is high, or low with
`active=low`.

There are three ways to press a button:

- in the browser client, with the mouse or the keyboard
- in a [scenario](testing.md#scenarios), by driving its pin: `s.gpio(6).set(false)`
  presses it and `s.gpio(6).release()` releases it
- with `--press-button N`, which holds a button down from the start. `N` is its position
  among all components, counted from 0. In the example above, the button is number 2

`--verbose` prints the state of the LEDs and buttons at the end of a run.

### SPI and I2C components

| Board | `st7789` | `w25q16` | EEPROM |
|---|:-:|:-:|:-:|
| Pico, Pico 2, XIAO RP2040, XIAO RP2350 | ✅ | ✅ | ❌ |
| Nucleo, Blue Pill | ❌ | ✅ | ✅ |
| Arduino UNO, XIAO CH32X035, both nRF52840 boards | ❌ | ❌ | ❌ |

A component answers only while the firmware has switched its pins to the matching
peripheral. At the end of a run, mimop warns about pins that were never switched. If
the pins belong to more than one controller, add `spi=1` or `i2c=1`.

`--screenshot` saves what an ST7789 shows at the end of the run:

```sh
mimop run fw.elf --board pico --timeout 2s \
    --component st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21 \
    --screenshot menu.png
```

The display accepts RGB565 pixels. For a taller panel, add `width=240,height=320`. The
picture is black while the display or its backlight is off.

### Components written in Rust

The [Pico and Nucleo-F411RE example](../mimop/tests/external_components.rs)
uses two components defined by the host. Load the firmware before attaching them.

1. Implement `mimop::components::external::Component` and either
   `spi_target::SpiTarget` or `i2c_target::I2cTarget` from the same crate.
   The type needs `Debug`, `Send`, `Sync` and an independent `Clone`.
   Give each instance a unique, stable ID (1–255 bytes).
2. Return board pin names from `pins()`. For SPI, declare SCK, MOSI or MISO
   (or both), and optional active-low CS. For I2C, declare SCL and SDA and
   return the address (`0x08`–`0x77`) from `address()`.
3. Pass the boxed target to `attach_spi_target` or `attach_i2c_target`.
   On STM32, import `bus_wiring::PinWiring` and call the method on the board.
   On RP, call it on `board.soc_mut().periph`.
4. To support `SaveState::save_state`, implement `save` and `restore`.
   Include any partial command or pending reply in the bytes (up to 2 MiB).
   Validate the bytes in `restore` and change `version()` when the format changes.
   The default `save` makes saving the board fail with the component ID.
5. Register a factory for each ID with `external::Registry::register_spi` or
   `register_i2c`. Each call to the factory must produce a fresh component
   with the original settings. Use `registry.restore(&mut board, &bytes)`.
   The running board changes only after all components and routes validate.

This API is for Rust hosts. The CLI, project files and web UI can only select
built-in models. GPIO-only extensions and custom displays are unsupported.

## I2C targets on the RP boards

On the Pico, Pico 2 and the two XIAO RP boards, an external master can talk to
firmware that acts as an I2C target. This [input file](testing.md#timed-input) writes
register number 3 to address 0x17 on I2C0, then reads two bytes at 100 kHz:

```toml
version = 1
[[event]]
tick = 2000000
i2c = { bus = 0, address = 0x17, write = [3], read = 2, restart = true, hz = 100000 }
```

Schedule the request after the firmware has enabled the target. Without `restart`, the
read begins with a STOP and a new START. The `i2c` method of scenarios takes the same
fields. In Rust, submit an `I2cTransfer` with `BoardInput::i2c_transfer`; after the
final STOP, `BoardInput::take_i2c_result` returns the bus number, an ACK flag for each
address and written byte, and the bytes read. The target can hold SCL low while the
firmware prepares data.

To connect the two I2C controllers of one chip in Rust, pass the pins of SDA0, SCL0,
SDA1 and SCL1 to `board.soc_mut().periph.i2c_bus.wire([4, 5, 6, 7])?`. The firmware has
to select I2C on all four. `i2c_bus.port(0).attach(model)` attaches a component model to
I2C0.

## USB serial port

`--usb` connects another program to the USB serial port (CDC ACM) of the firmware, over
a virtual full-speed cable:

```sh
mimop run usb_serial.elf --board pico --usb pty
# usb: pty /dev/pts/5
```

Open the printed path in a serial terminal. The firmware starts when the terminal has
connected. The endpoints are the same as for [`--uart`](#uart), including `,nowait`.
If the terminal does not keep up, output is lost.

`mimop check` stores the output in a file and can compare it:

```sh
mimop check hello_usb.elf --usb file:hello.txt --timeout 2s --expect-usb-contains 'Hello'
```

`--expect-usb` compares the whole output. `--record-input usb.jsonl` records the cable,
DTR and the bytes sent to the firmware. To replay them, use `--input usb.jsonl` with the printed
`--timeout`, and leave out `--usb`.

In the [browser client](browser.md#board), click the USB connector to plug in the cable.
The Pico and Pico 2 have a **USB serial** sample to try it with.

| Board | USB |
|---|---|
| Pico, Pico 2, XIAO RP2040, XIAO RP2350, Blue Pill, both Nucleo-144 | ✅ |
| Nucleo-F411RE, F446RE, L476RG | The board has no connector for the USB pins of the MCU. Rust tests can add one with `board.wire_usb_pa11_pa12()` |

Limits:

- Only the first serial port of the firmware is connected. HID and other device
  classes, and firmware that acts as a USB host, are not supported.
- RISC-V firmware on the RP2350 has to poll the USB registers, because interrupts do not work
  there yet.

## Ethernet

The two Nucleo-H7 boards have an Ethernet port. The cable is unplugged unless you
pass `--ethernet`.

```sh
mimop run fw.elf --board nucleo-h743zi2 --ethernet --pcap out.pcap --timeout 3s
tshark -r out.pcap
```

There are three ways to send frames to the firmware:

- **A pcap file.** `--pcap-in in.pcap --pcap-in-at 2s` sends its frames, starting
  at that virtual time and keeping their distances. It takes classic pcap;
  convert pcapng with `editcap -F pcap`.
- **An [input file](testing.md#timed-input)** with `ethernet = "plug"`, `"unplug"`
  or `"frame"` events.
- **A [scenario](testing.md#scenarios)**, which can answer what the firmware
  sends. [nucleo_eth_udp.ts](../examples/scenarios/nucleo_eth_udp.ts) resolves
  the address and exchanges UDP packets.

The link needs 100 ms to come up, and firmware takes longer to notice. Frames
sent earlier are lost, and the run ends with a warning that counts them. To
avoid waiting in every run, boot once and restore:

```sh
mimop run fw.elf --board nucleo-h743zi2 --ethernet --timeout 2.5s --save-state up.state
mimop run --load-state up.state --pcap-in in.pcap --pcap-in-at 1ms --pcap out.pcap --timeout 5ms
```

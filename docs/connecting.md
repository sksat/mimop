# Connect to the outside

## Open a native workbench

Use `mimop serve` to choose firmware, change boards and wire components
in the browser while the emulator runs in the CLI process. Use
[`mimop run --web`](#watch-a-native-run-in-the-browser) to follow a fixed
run with a timeout or input recording.

```sh
mimop serve
mimop serve fw.elf --board pico
mimop serve ./my-project
```

Open the private URL printed on stderr. With no file the board is empty.
A firmware file or project opens paused. Select **Run** to start. Pause
before changing boot settings, saving state or restoring a snapshot.
You can open the same URL in another tab and select **Take control**.
Changing boards replaces the session for everyone.

Projects can specify a board, firmware, components and MMIO policy.
Scenarios, custom load addresses, silicon overrides and project ROM boot
are unavailable here. Select a boot ROM in the workbench.

Press Ctrl+C to stop the server. The default address is `127.0.0.1:0`.
Use `--listen 127.0.0.1:8080` for a fixed port. The token precautions and
development build options below apply to both commands.

## Watch a native run in the browser

```sh
mimop run fw.elf --board pico --web --record-input inputs.json
```

Open the URL printed on stderr. Execution starts immediately at real time and
continues until you press Ctrl+C. `--speed 0.5` runs at half speed, `--speed max`
as fast as possible, and `--timeout 10s` ends the run after 10 s of virtual time.

The first tab controls the board. Other tabs can watch or select **Take
control**. You can pause, step, resume, change speed, operate the board and
type into a UART. For RTT and defmt output, add `--rtt`. A takeover releases
held buttons and driven pins immediately. A disconnect releases them after
a short delay. The recording includes these releases.

When the run ends, the page shows its last state. Close the connected tabs or
press Ctrl+C to exit.
Use a separate run for GDB, BMP, semihosting or a scenario.

Keep the printed URL private. Anyone with it can take control. The browser
removes the token from the address bar and retains it for reloads in that tab.
The default listener uses a free port on 127.0.0.1. An explicit address such
as `--web=192.168.1.10:8080` exposes unencrypted traffic. For remote use,
keep the listener on loopback and forward the same port through SSH.

For a development build, run `(cd web && pnpm build)` and add
`--web-root web/dist` to the command.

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

## Sample projects and GPIO controls

Open **Firmware** and choose a sample to load its firmware, display and
controls together. Opening your own ELF keeps the current wiring. A sample
scenario opens as a draft. You can decline to replace an existing draft.

On Pico, choose **DMA Pico game console** and press **Run** to see the
240×240 ST7789 menu. Startup can take tens of seconds. The display stays
black while the panel or backlight is off. On narrow screens, switch between
**Board** and **Components**.

Touch the direction and center buttons, or focus the components area and use
the keyboard. The first joystick uses the arrow keys and Enter or Space.
The second uses WASD and F. Pausing releases held controls. Share includes
the wiring, and recorded GPIO inputs can be exported as a scenario.

WS2811 lights and I2S audio are unavailable.

Use the same control descriptions with the CLI to check the wiring.

```sh
mimop run fw.elf --board pico --timeout 1s \
    --component joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A \
    --component button,pin=GP7,name=B
```

A press drives low by default. Append `,active=high` to drive high instead.
Release stops driving the pin. In a TypeScript scenario, use
`s.gpio(6).set(false)` to press A and `s.gpio(6).release()` to release it.
Use up to eight controls (including LEDs) in addition to
eight bus components. Give each control a unique name of 1–16 ASCII letters,
digits, underscores or hyphens. Each input control needs its own pins, separate
from bus components and onboard buttons.

An LED observes a pin without driving it. Several LEDs can share a pin.
The web client shows their live states. Use `--verbose` for final LED and
button states in the run summary. This example starts with the first
component pressed. Component indices start at zero and include bus chips.

```sh
mimop run fw.elf --board pico --timeout 1s --verbose \
    --component button,pin=GP7,name=B,active=high --press-button 0 \
    --component led,pin=GP2,name=Status
```

For the same LED in `mimop.toml`, add the following entry. The LED lights
when the pin is high. Add `active = "low"` for an active-low LED.

```toml
[[components]]
id = "status"
type = "led"
name = "Status"
pins = { pin = "GP2" }
```

<a id="spi-and-i2c-devices"></a>

## SPI and I2C components

On Pico, Pico 2 and both XIAO RP boards, use GPIO numbers to connect
`spi-loopback`, `spi-echo`, `spi-regs`, `w25q16` or a four-wire ST7789.
For example, save the screen at the end of a run with

```sh
mimop run fw.elf --board pico --timeout 2s \
    --component st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21 \
    --screenshot menu.png
```

The ST7789 accepts RGB565. The default is 240×240. Append
`,width=240,height=320` for a taller panel. The PNG is black when the
display or backlight is off.

On the STM32 boards, `--component` wires a W25Q flash or a 24Cxx EEPROM to pins:

```sh
mimop run fw.elf --board nucleo-f411re \
    --component w25q16,sck=PA5,miso=PA6,mosi=PA7,cs=PB6 \
    --component 24c02@0x50,scl=PB8,sda=PB9
```

A component answers only while the firmware has switched those pins to the matching
peripheral. The run ends with a warning for each pin that never was.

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

In the browser, choose **USB serial** from the firmware menu on Pico or
Pico 2 and click **Run**. Click the USB socket on the board, or select
**USB** in the terminal and click **Connect USB**. Type a line to see
the sample echo it. Click the socket again to unplug.

Reset keeps the cable connected. Loading new firmware or changing boards
unplugs it. Loading a snapshot restores the saved connection. In a shared
session, take control to connect or type.

Use `--usb` to connect another program to the first CDC ACM serial port
provided by your firmware. This command plugs in a virtual full-speed USB
cable, prints the terminal path on stderr and waits for you to open it.

```sh
mimop run usb_serial.elf --board pico --usb pty
# usb: pty /dev/pts/5
```

Open the printed path in a serial terminal. DTR follows the connection.
Close the terminal to disconnect and press Ctrl+C to stop mimop.
As with [UART](#uart), you can use `pty:LINK`, `tcp:PORT` or append
`,nowait` to start before a client connects. A slow client can lose output.

For an output file, mimop raises DTR when the port is ready.

```sh
mimop check hello_usb.elf --usb file:hello.txt --timeout 2s --expect-usb-contains 'Hello'
```

Use `--expect-usb` for an exact match. Record cable changes, DTR and input
bytes with `--record-input usb.jsonl`. Replay with `--input usb.jsonl`
and the printed `--timeout` value, omitting `--usb`. The host queues up to
4096 bytes, even before the port is ready.
When full, mimop waits for space before reading more from the terminal.

Supported boards are Pico, Pico 2, both XIAO RP boards, Blue Pill and both
Nucleo-144 boards. The F411RE, F446RE and L476RG Nucleo boards have no MCU
USB connector. Rust tests can wire one with `board.wire_usb_pa11_pa12()`.
Hazard3 firmware must poll the USB registers. HID and firmware acting as a
USB host are unsupported.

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

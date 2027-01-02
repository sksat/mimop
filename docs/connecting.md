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

### UART flow control

On STM32, enable `CR3.CTSE` and select the CTS pin in firmware. Drive CTS high
with a GPIO input event to hold the next byte, then low to resume. For USART2
on the Nucleo F411RE and F446RE, select AF7 on PA0 for CTS and PA1 for RTS.
The Blue Pill's USART1 uses PA11 and PA12.

With `CR3.RTSE`, paced board input returns `QueueFull` while a frame is on
the wire or the receiver signals that it is full. Retry after advancing virtual
time. `BoardInput::set_uart_rx_baud_override` sets the pacing rate at the
current system clock. Pass `None` to resume register-derived timing.
Immediate byte injection bypasses pacing. A PTY carries only bytes.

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
| `ws2812` | RGB strip or matrix on the RP2040, RP2350 and CH32X035 | `pin` |
| `st7789` | Colour display, 240×240 by default | `sck`, `mosi`, `dc`, `cs`, `rst`, `bl` |
| `w25q16` | SPI flash, 2 MiB | `sck`, `mosi`, `miso`, `cs` |
| `24c01`, `24c02`, `24c32`, `24c64`, `24c128`, `24c256` | I2C EEPROM, 128 bytes to 32 KiB | `scl`, `sda` |
| `sram`, `nor`, `nand`, `sdram` | Parallel memory on the FMC of the Nucleo-H743ZI2 and H753ZI, with `bank` and `size` or `image` | fixed |
| `audio` | Source or sink of audio samples for I2S and SAI, see [Audio](#audio) | `ck`, `ws`, `sdout`, `sdin`, `mck` |
| `spi-loopback`, `spi-echo`, `spi-regs` | Test devices for an SPI driver: MOSI connected to MISO, an echo that lags one byte, a register file | `sck`, `mosi`, `miso` and optionally `cs` |

Up to eight SPI, I2C and memory components and up to eight buttons, joysticks and LEDs can be
connected. In a [project](projects.md), the same components are listed in `mimop.toml`. The
[browser client](browser.md#components) shows them with their wires.

### WS2812 pixels

Connect DIN on the first pixel to the GPIO driven by the firmware. For eight
pixels in two rows of four on a Pico, use
`--component ws2812,pin=GP16,width=4,height=2`. For a strip, leave out
`height`. Each dimension defaults to 1. One chain can have up to 1024 pixels.
The browser fills rows from left to right in wire order.

Send the green, red and blue bytes in that order, most significant bit first.
Use `order=rgb` for red first. Hold the pin low for at least 50 µs after the
last bit. The decoder accepts the 800 kHz timings used by the Pico examples.
In a scenario, `s.pixel(0)` reads the first pixel as red, green and blue. Without a `ws2812`
component it reads the RGB LED on a XIAO RP2040, XIAO RP2350 or XIAO CH32X035.
Rust applications can read all pixels with `BoardSignals::strip_frame()`, and those on the
board with `BoardSignals::board_pixels()`.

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
| Arduino UNO, Arduino Nano | ✅ | ✅ | ✅ |
| nRF52840 DK, XIAO nRF52840 | ✅ | ✅ | ✅ |
| XIAO CH32X035 | ❌ | ❌ | ❌ |

`--component sram,bank=1,size=1048576` connects a blank memory of 1 MiB, and `image=data.bin`
one with the contents of a file. mimop never writes to that file. SRAM and NOR use the FMC
banks 1 to 4, SDRAM the banks 1 and 2, and NAND has one bank. The firmware has to configure
the FMC and its pins first, as on the real board.

On the UNO, use `--component 24c02@0x50,sda=A4,scl=A5` or
`--component i2c-regs@0x08,sda=PC4,scl=PC5`. These are fixed connections.
Host transfers can reach these components even while TWI is disabled.
Pull-ups affect GPIO reads independently.

On boards with a pin mux, a component answers only while the firmware has switched its pins to the matching
peripheral. At the end of a run, mimop warns about pins that were never switched. If
the pins belong to more than one controller, add `spi=1` or `i2c=1`.

`--screenshot` saves what an ST7789 shows at the end of the run:

```sh
mimop run fw.elf --board pico --timeout 2s \
    --component st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21 \
    --screenshot menu.png
```

For a smaller ST7789 panel, set `width` and `height` in pixels. Set `x_offset` and
`y_offset` to the first visible column and row in the 240×320 memory. Both default
to zero. For example, if a 240×135 panel starts at row 53, use
`--component st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21,height=135,y_offset=53`.
For a 240×280 panel starting at row 20, use `height=280,y_offset=20`.

The display accepts RGB565 pixels. For a taller panel, add `width=240,height=320`. The
picture is black while the display or its backlight is off.

### Audio

An `audio` component sits at the other end of an I2S or SAI connection. `sdout` is the data
that the MCU sends, `sdin` the data that it receives, and `mck` the optional master clock.
Name the controller with `i2s=N`, or with `sai=` and the block:

```sh
mimop run fw.elf --board nucleo-f411re --component audio,ck=PB13,ws=PB12,sdout=PB15,sdin=PB14,i2s=2
mimop run fw.elf --board nucleo-f446re --component audio,ck=PB10,ws=PA3,sdout=PB2,sai=1A
```

| Board | Connections |
|---|---|
| Nucleo-F411RE | I2S, both directions with I2S2ext and I2S3ext |
| Nucleo-F446RE | I2S in one direction, SAI. For both directions add a second component with `source=1`, which shares `ck` and `ws` of the first |
| Nucleo-G071RB | I2S in one direction |
| Nucleo-L476RG | SAI |
| Nucleo-H743ZI2, H753ZI | I2S in both directions, SAI |
| nRF52840 boards | I2S in both directions |

A Rust test reads the samples with `take` and supplies input with `enqueue` on
`mimop::components::audio::AudioPort`. Each sample has its time, channel and value. Without
input the MCU receives silence.

### Components written in Rust

A Rust program that uses the [`mimop` crate](testing.md#test-from-rust) can connect SPI and
I2C components of its own, on every RP and STM32 board. This one is an I2C temperature
sensor that answers each read with the next two bytes of its reading. Add `mimop-nucleo-f411re` for the board in this example.

```rust
use mimop::Emulator;
use mimop::components::{external::Component, i2c_target::I2cTarget};
use mimop::{bus_component::BusSignal, time::Tick};

#[derive(Clone, Debug)]
struct Thermometer {
    reading: [u8; 2],
    next: usize,
}

impl Component for Thermometer {
    fn id(&self) -> &str {
        "thermometer"
    }
    fn version(&self) -> u32 {
        1
    }
    fn pins(&self) -> Vec<(BusSignal, String)> {
        vec![(BusSignal::Scl, "PB8".into()), (BusSignal::Sda, "PB9".into())]
    }
}

impl I2cTarget for Thermometer {
    fn address(&self) -> u8 {
        0x48
    }
    fn start(&mut self) {
        self.next = 0;
    }
    fn write(&mut self, _byte: u8) -> bool {
        true // acknowledge
    }
    fn read(&mut self) -> u8 {
        let byte = self.reading[self.next % 2];
        self.next += 1;
        byte
    }
    fn stop(&mut self) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut board = Emulator::new(mimop_nucleo_f411re::NucleoF411re::new)?;
    board.load_firmware(&std::fs::read("fw.elf")?)?;
    board.attach_i2c_target(Box::new(Thermometer { reading: [0x19, 0x80], next: 0 }))?;
    board.run_until(Tick(16_000_000))?; // 1 s at 16 MHz
    print!("{}", String::from_utf8_lossy(board.uart_tx(0)));
    Ok(())
}
```

- Load the firmware first. Loading replaces the board together with its components.
- To receive general calls (writes to address 0), return `true` from
  `I2cTarget::accepts_general_call`.
- An SPI component implements `spi_target::SpiTarget`. Its `pins()` are `Sck`, `Mosi`,
  `Miso` or both, and optionally `Cs` (active low).
- Use the same methods on RP boards with RP pin names such as `GP5` and `GP4`.
- To save the state of the board, also implement `save` and `restore` of `Component`. Then
  call `restore_state` on an emulator with the same targets attached. It keeps a clone of each
  target as a factory, keyed by `id`. Give each target a distinct ID.

[external_components.rs](../cli/tests/external_components.rs) has an SPI component, a Pico
and a state saved during a transfer. A component of your own cannot be selected in
`--component`, `mimop.toml` or the browser client, and displays are limited to `st7789`.

## RP and STM32 serial wiring

On RP and STM32 boards, an external master can clock an SPI
slave after the firmware has enabled it. This timed input sends three words.

```toml
version = 1
[[event]]
tick = 15000000
spi = { bus = 0, words = [1, 2, 3], hz = 1000000 }
```

Use the same fields with `s.spi({bus: 0, words: [1, 2, 3], hz: 1000000})` in
TypeScript, or pass a `mimop::board_io::SpiTransfer` to a Rust scenario's
`spi` method or `BoardInput::spi_transfer`. The host addresses the controller
directly and follows its frame format, clock mode and word width.
On RP, use bus 0 or 1, keep the clock at or below
one twelfth of clk_peri and supply an eight-bit command for each Microwire word.
On STM32, use the peripheral number (1 for SPI1 through 6 for SPI6 where
present). For example, `s.spi({bus: 2, words: [0x58, 0], hz: 10000})`
clocks two 8-bit frames on SPI2. For H7 frames wider than 16 bits,
provide two words per frame, high word first. Results use the same layout.
Wait for the transfer to finish before submitting another on the same bus.
`BoardInput::take_spi_result` returns transactions in completion order.
The result contains `bus` and `words`, with `None` for disabled output or an
empty transmit FIFO. On H7, the first frame with an empty FIFO and
`UDRDET=00` is unpredictable and returns `None`. Subsequent frames carry the
configured pattern until firmware clears UDR. The browser bindings use JSON
and the same method names.
With `mimop serve`, send a `board_input` action such as
`{"kind":"spi","transfer":{"bus":1,"words":[42],"hz":100000}}` and poll
`take_spi_result`. A missing result or word is JSON `null`.

To wire two STM32 controllers in Rust, supply the master first. Each tuple
contains the SPI number and the SCK, MOSI and MISO pins as port × 16 + pin.
This F411 example connects PA5, PA7 and PA6 to PB13, PB15 and PB14.
Select AF5 on both ends, match the clock modes and select the slave with
software NSS or the master's hardware NSS output.

```rust,ignore
board.soc_mut().bus_mut().wire_spi((1, [5, 7, 6]), (2, [29, 31, 30]))?;
```

For I2C, see [I2C targets](#i2c-targets) for pin order and bus numbers.

To connect both ports of one RP chip in Rust, use the following pin order.
Select the corresponding GPIO functions in firmware. Each TX connects to
the other RX, and each RTS connects to the other CTS. SPI shares SCK and FSS.

```rust,ignore
let p = &mut board.soc_mut().periph;
// TX, RX, CTS, RTS on UART0 then UART1
p.io_bank0.wire_uart([0, 1, 2, 3, 4, 5, 6, 7])?;
// RX, FSS, SCK, TX on SPI0 then SPI1
p.spi_bus.wire([16, 17, 18, 19, 8, 9, 10, 11])?;
```

Select matching formats on both SPI ports and enable slave mode on one.
An external UART peer can also drive a CTS GPIO high to pause transmission
after the current character. On RP2350, UART_AUX selects TX and RX on the
alternate pair. Use the regular UART function for CTS and RTS.

## nRF52840 serial wiring

On the nRF52840 DK and XIAO nRF52840, the same SPI input and result methods
work with SPIS0, SPIS1 and SPIS2. Use bus 0, 1 or 2 and eight-bit words.
The host follows the target's clock mode and bit order and selects it for the
whole request. It receives DEF while the CPU owns the semaphore and ORC when
the transmit buffer runs out.

To connect peripherals on the same chip, call `wire_serial` on either Rust board.
Each pair connects two pins. Use numbers 0–31 for P0 and 32–47 for P1.
For example, connect SPIM0 to SPIS2 and drive CSN from P0.05.

```rust,ignore
// SCK, MOSI, MISO, CSN
board.wire_serial(&[[2, 12], [3, 13], [4, 14], [5, 15]])?;
```

Select these pins with PSEL and use matching CPOL and CPHA. Start with CSN high.
For TWIM0 and TWIS1 only the SCL and SDA pairs are needed. Each call replaces
the set of pairs. Use one master per bus. Driving the TWIM SCL pin low also pauses the transfer.

## I2C targets

On every board except the XIAO CH32X035, an external master can talk to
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

On both nRF52840 boards, use bus 0 or 1 for TWIS0 or TWIS1. Either enabled
address can match. PREPARERX or PREPARETX supplies the buffer. If firmware
suspends the target, it must also issue RESUME.

Host transfers use 7-bit addresses. On RP and STM32 boards, address 0 sends
a general call write to targets that enable it. Rust components can opt in
with `I2cTarget::accepts_general_call` and hold SCL low by returning extra
peripheral clock cycles from `I2cTarget::stretch_cycles`.

On STM32 boards, use bus 1 for I2C1, 2 for I2C2 and so on. For example,
use `s.i2c({ bus: 1, address: 0x17, write: [3], read: 2, restart: true, hz: 100000 })`
in a TypeScript scenario. Submit one request at a time per bus.
For SMBus, drive the alert input with `bus.set_i2c_smba(id, low)` and
sample the device's output with `bus.i2c_smba_low(id)`. These use the
SoC's `I2cId` and bypass GPIO routing.

To use a firmware master, including for 10-bit addresses, wire one pair
of STM32 controllers. Each tuple gives the controller number and the
SCL and SDA pins as port × 16 + pin. This F411 example connects PB6 to
PB10 and PB7 to PB9. Select AF4 on PB6, PB7 and PB10 and AF9 on PB9.

```rust,ignore
board.soc_mut().bus_mut().wire_i2c((1, [22, 23]), (2, [26, 25]))?;
```

The UNO accepts bus 0. Use address 8 for the Arduino Wire slave examples.
Address 0 sends a general call write when the firmware enables TWGCE.
With `mimop serve`, send a `board_input` command with an action such as
`{"kind":"i2c","transfer":{"bus":0,"address":8,"read":6,"hz":100000}}`.
The `take_i2c_result` command returns the oldest completed result or `null`.
The browser bindings accept the transfer as JSON in `i2c_transfer` and return
JSON from `take_i2c_result`.

On RP boards, to connect the two I2C controllers of one chip in Rust, pass the pins of SDA0, SCL0,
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
| Pico, Pico 2, XIAO RP2040, XIAO RP2350, Blue Pill, both Nucleo-144, nRF52840 DK, XIAO nRF52840, XIAO CH32X035 | ✅ |
| Nucleo-F411RE, F446RE, L476RG | The board has no connector for the USB pins of the MCU. Rust tests can add one with `board.wire_usb_pa11_pa12()` |

Limits:

- Only the first serial port of the firmware is connected. HID devices can enumerate,
  but the host does not read HID reports.

## USB devices

`--usb-peer` attaches a virtual device to firmware that acts as USB host. It works on
the XIAO CH32X035 and boards with an RP2040 or RP2350.

```sh
mimop run usb_host.elf --board xiao-ch32x035 --usb-peer keyboard
mimop run usb_host.elf --board xiao-ch32x035 --usb-peer hub:keyboard,cdc,storage
mimop run usb_host.elf --board xiao-ch32x035 --usb-peer board:usb_device.elf
```

| Value | Device |
|---|---|
| `keyboard` | HID keyboard, low speed |
| `cdc` | Serial port (CDC ACM) |
| `storage` | USB drive with 2048 sectors, empty at the start. Saved states keep what the firmware writes |
| `iso` | Isochronous test device with packets of up to 64 bytes |
| `hub:A,B,…` | A hub with one to seven of these devices, on ports 1, 2 and so on |
| `board:FILE` | A second board of the same model running FILE as a USB device |

`--usb-peer` cannot be combined with `--usb`. In a [project](projects.md), set `usb_peer` in
`[[boards]]` to the same value.

On RP boards, use `--usb-peer board:device.elf` to run both firmwares together.
For a virtual device, the port supplies power by default. Add `switched:`, as in
`--usb-peer switched:keyboard`, to let the host’s VBUS enable signal control power.

In Rust, connect two RP systems with the same clock rate and tick using
`mimop_rp_common::usb::Pair::new(host, device)`. Advance both with
`pair.run_until(tick)`. Save both systems at the same tick and pass the restored
systems to `Pair::resume`.

After the device connects, reset the bus before enumeration. If the host firmware
doesn’t set `SIE_CTRL.RESET_BUS`, import `mimop::usb::{BusEvent, UsbHost}`, call
`pair.host.bus_event(BusEvent::Reset)?` and advance the pair through the 10 ms reset.

An [input file](testing.md#timed-input) sends data from the device. This line presses the A key
on port 1 of a hub:

```jsonl
{"tick":4800000,"usb":"peer","text":"input:1","bytes":[0,0,4,0,0,0,0,0]}
```

| `text` | `bytes` | Effect |
|---|---|---|
| `input:PORT` | An 8-byte keyboard report or serial data | The host receives them |
| `sector:PORT:N` | 512 bytes | Writes sector N of a drive |
| `connect:PORT`, `disconnect:PORT` | empty | Plugs a device into the hub or unplugs it |
| `detach` | empty | Unplugs everything |

PORT is 0 for a device without a hub.

## CAN

The STM32F103, F446 and L476 boards have classical CAN controllers. Those of the H743 and
H753 also support CAN FD.

### One board

In a [scenario](testing.md), `s.can(0)` is the other node on the cable of CAN1, and
`s.can(1)` that of CAN2:

```ts
const can = s.can(0);
can.acknowledge();
can.send({ id: 0x123, data: [1, 2] });
const reply = await s.wait(can.frame({ id: 0x456 }), { within: "5ms" });
```

| Function | Use |
|---|---|
| `acknowledge()` | Acknowledges what the firmware sends. Without it, the firmware gets an error and retries. |
| `send(frame)` | Sends a frame at the bit rate of the firmware, which must have set up the controller. `extended` selects a 29-bit identifier, and `remote` with `dlc` a remote frame. `fd` selects a CAN FD frame with up to 64 bytes, and `brs` sends its data at the data bit rate. |
| `frame(match)` | Waits for a frame of the firmware. `id`, `extended`, `remote`, `fd`, `brs` and `data` are optional. |

[nucleo_can_reply.ts](../examples/scenarios/nucleo_can_reply.ts) is a complete example. In
Rust, `Scenario::can` has the same functions.

### Several boards

`mimop can` joins boards to one cable and prints each frame as a line of JSON.

```sh
mimop can bus.json --vcd bus.vcd
```

```json
{
  "boards": [
    { "board": "nucleo-f446re", "firmware": "sender.elf", "controllers": [0] },
    { "board": "nucleo-l476rg", "firmware": "receiver.elf" }
  ],
  "inject": [
    { "at": "5ms", "bitrate": 500000, "frame": { "id": 291, "data": [42] } }
  ],
  "expect": [{ "id": 291, "data": [42] }],
  "until": "10ms"
}
```

| Key | Meaning |
|---|---|
| `boards` | The boards on the cable. `firmware` is relative to the JSON file. `controllers` counts from 0 and is `[0]` by default. |
| `inject` | Frames from a node outside the boards. This node also acknowledges the boards. |
| `bitrate`, `data_bitrate` | The bit rate of an injected frame, and of the data of a CAN FD frame with `brs` |
| `sample_point`, `data_sample_point` | The part of the bit before the sample point, such as `0.8`. The default is that of Linux: 0.875 up to 500 kbit/s, 0.8 up to 800 kbit/s and 0.75 above. |
| `expect` | All delivered frames in order. A difference fails the run. |
| `until` | End of the run |

A frame can have `extended`, `remote` with `dlc`, `fd`, `brs` and `esi`. All nodes of a bus
with `brs` need similar sample points, as on real hardware. Otherwise the run reports a
`Stuff` error.

The times in the output are in picoseconds. `--vcd` records the level of the bus.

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

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/mimop-readme-dark.svg">
    <img src="assets/logo/mimop-readme-light.svg" alt="mimop" width="327">
  </picture>
</h1>

English | [日本語](https://github.com/sksat/mimop/blob/main/README.ja.md)

[![CI](https://github.com/sksat/mimop/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/mimop/actions/workflows/ci.yml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/sksat/mimop/blob/main/LICENSE)

mimop (*mimic* + *operation*) is a microcontroller emulator that runs firmware for
boards such as the Raspberry Pi Pico, Arduino UNO and STM32 Nucleo, on the command
line or in a browser. Besides the CPU, it emulates the chip's peripherals and the
LEDs and buttons on the board.

- **Debugging.** Read UART output and debug logs (RTT, defmt), record pins as
  waveforms, or attach GDB or probe-rs.
- **Automated tests.** Time is virtual, so the same firmware with the same inputs
  gives exactly the same result every time, also in CI.
- **Connections.** Talk to the firmware from a serial terminal, or exchange
  Ethernet frames with it.
- **Clear limits.** If firmware uses a feature that mimop does not emulate, the
  run stops and says which one.

The current version is 0.x: the command line and library APIs may change
incompatibly.

## Quick start

You need Rust 1.101 or later.

```sh
git clone https://github.com/sksat/mimop
cd mimop
cargo install --path cli --locked

# Build a small Raspberry Pi Pico firmware and run it
rustup target add thumbv6m-none-eabi
cd examples/rp2040-rtt-hello
cargo build --release
mimop run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 200ms
```

```text
Hello from mimop!
```

mimop also runs in a browser; see [Browser version](#browser-version).

## Boards

| Board | `--board` | MCU |
|---|---|---|
| Arduino UNO | `arduino-uno` | ATmega328P |
| Raspberry Pi Pico | `pico` | RP2040 |
| Raspberry Pi Pico 2 | `pico2` | RP2350 |
| Seeed Studio XIAO RP2040 | `xiao-rp2040` | RP2040 |
| Seeed Studio XIAO RP2350 | `xiao-rp2350` | RP2350 |
| Seeed Studio XIAO CH32X035 | `xiao-ch32x035` | CH32X035 |
| ST Nucleo-G071RB | `nucleo-g071rb` | STM32G071 |
| Blue Pill | `blue-pill` | STM32F103 |
| ST Nucleo-F411RE | `nucleo-f411re` | STM32F411 |
| ST Nucleo-F446RE | `nucleo-f446re` | STM32F446 |
| ST Nucleo-L476RG | `nucleo-l476rg` | STM32L476 |
| ST Nucleo-H743ZI2 | `nucleo-h743zi2` | STM32H743 |
| ST Nucleo-H753ZI | `nucleo-h753zi` | STM32H753 |

## MCU features

| | ATmega328P | RP2040 | RP2350 | STM32 G071 | STM32 F103 | STM32 F411 / F446 | STM32 L476 | STM32 H743 / H753 | CH32X035 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| CPU | AVR | 2× Cortex-M0+ | 2× Cortex-M33<br>2× Hazard3 🟡 | Cortex-M0+ | Cortex-M3 | Cortex-M4F | Cortex-M4F | Cortex-M7 | QingKe V4C |
| Instruction set | 🟡 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | 🟡 |
| DSP instructions | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · |
| FPU | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · |
| MPU | · | ✅ | ✅ | ✅ | · | ✅ | ✅ | ✅ | · |
| TrustZone | · | · | 🟡 | · | · | · | · | · | · |
| GPIO | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| SPI | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | ❌ |
| I2C | 🟡 | [🟡](docs/boards.md#i2c-on-rp-boards) | [🟡](docs/boards.md#i2c-on-rp-boards) | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | ❌ |
| Timer / PWM | 🟡 | ✅ | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| ADC | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| DMA | · | [🟡](docs/boards.md#rp2040) | [🟡](docs/boards.md#rp2350) | ✅ | ✅ | ✅ | ✅ | ✅ | 🟡 |
| PIO | · | ✅ | ✅ | · | · | · | · | · | · |
| Ethernet | · | · | · | · | · | · | · | ✅ | · |
| Flash controller | ✅ | 🟡 | 🟡 | ❌ | ❌ | ❌ | ❌ | ✅ | ❌ |
| Watchdog | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Deep sleep | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | 🟡 | 🟡 | ❌ |
| USB device | · | 🟡 | 🟡 | · | 🟡 | 🟡 | 🟡 | 🟡 | ❌ |
| USB host | · | ❌ | ❌ | · | · | ❌ | ❌ | ❌ | ❌ |

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this MCU

Deep sleep means the modes that stop clocks or power, such as Stop and Standby on
the STM32.

[Board support](https://github.com/sksat/mimop/blob/main/docs/boards.md) lists
the details and the limits. Embassy, FreeRTOS, Zephyr, Tock, F Prime and Hubris run
on many of these boards; see
[operating systems](https://github.com/sksat/mimop/blob/main/docs/operating-systems.md).

## Speed

| What the firmware does | Board | Native | Browser |
|---|---|--:|--:|
| Blinks, sleeping in between | Nucleo-F411RE, 16 MHz | 360x | 190x |
| Runs FreeRTOS tasks | Pico 2, 150 MHz | 680x | 370x |
| Waits for Ethernet frames | Nucleo-H743ZI2, 64 MHz | 31x | 15x |
| Blinks with a busy-wait delay | Arduino UNO, 16 MHz | 28x | 14x |
| Drives WS2812 LEDs with PIO and DMA | Pico, 125 MHz | 1.5x | 0.9x |
| Computes on one core, never sleeping | Pico, 125 MHz | 2.4x | 1.1x |
| | Nucleo-H743ZI2, 64 MHz | 3.5x | 2.0x |
| Computes on both cores, never sleeping | Pico, 125 MHz | 1.1x | 0.6x |
| | Pico 2, 150 MHz | 0.7x | 0.5x |
| Polls a UART in a loop | Pico, 125 MHz | 0.5x | 0.3x |

1x is real time. Firmware that sleeps runs much faster than that, because mimop
skips to the next event. For firmware that computes all the time, the number
depends on the clock it sets: twice the clock gives half the number.

Measured with
[`perf/speed.mjs`](https://github.com/sksat/mimop/blob/main/perf/speed.mjs) on a
Ryzen 7 7840U laptop, with Chromium 145 as the browser.

## Browser version

The browser version runs the same emulator, compiled to WebAssembly, on a drawing
of the board. It emulates every board in the table above and runs entirely in the
page: the firmware you open is not uploaded anywhere.

- **Firmware.** Open your own ELF, or pick a sample. The samples include Embassy,
  FreeRTOS and a Zephyr shell that you can type into.
- **Board.** LEDs light up on the drawing. Click a button or a pin to change its
  level, and set the voltage of an ADC input with a slider.
- **Devices.** Connect an SPI flash or an I2C EEPROM to the STM32 boards. On the
  Nucleo-H743ZI2 and H753ZI you can also plug in Ethernet and save the frames as
  a pcap file.
- **Scenarios.** Write timed inputs and checks in TypeScript, or turn the inputs
  you made by hand into a scenario. The CLI runs the same file.
- **Sharing.** A link can carry the board, the firmware, the scenario and the
  paused state. An ELF of your own has to be small enough to fit in the link.

GDB, probe-rs and waveform files are available only on the command line.

There is no hosted version yet. To run it locally you need
[wasm-pack](https://github.com/rustwasm/wasm-pack) 0.14, clang, Node.js 24 or later
and pnpm 10:

```sh
./web/bindings/build-wasm.sh
cd web
pnpm install --frozen-lockfile
pnpm dev
```

Then open <http://localhost:5173>. The samples are built separately, because they
need the cross toolchains; see
[web/README.md](https://github.com/sksat/mimop/blob/main/web/README.md).

## CLI usage

```sh
# Print UART output for one virtual second on a Pico (125 MHz)
mimop run fw.elf --board pico --timeout 1s

# Check the XIAO blink and UART sample
mimop check xiao-ch32x035-blink-uart.elf --board xiao-ch32x035 --timeout 3ms --expect-uart-contains XIAO

# Record a pin and UART 0 as a waveform
mimop run fw.elf --vcd out.vcd --vcd-signals 'gpio25,uart0.*' --timeout 100ms

# Wait for GDB
mimop run fw.elf --gdb 1234

# Talk to the firmware from a serial terminal
mimop run fw.elf --uart 0=pty:/tmp/board
```

`--timeout` accepts a duration (`1s`) or an absolute cycle count (`125000000tick`).
The default of 100,000 cycles is under 1 ms on a Pico. Firmware can be ELF,
UF2, Intel HEX or a raw binary (the STM32 boards take ELF only).

`probe-rs run` flashes an emulated Nucleo-H743ZI2 and prints its defmt log:

![probe-rs erases and programs the emulated board, then prints the defmt log of the firmware](assets/demo/probe-rs.gif)

The Zephyr shell in a serial terminal:

![picocom connects to the emulated UART, and the Zephyr shell answers commands](assets/demo/zephyr-shell.gif)

## Scenarios

A scenario is a TypeScript function that waits for what the firmware does, gives it
input, and checks the result. This one waits for `ready` on the UART, presses a
button (GPIO2), and expects the LED (GPIO25) and the line `pressed` within 100 ms:

```ts
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
```

```sh
mimop run fw.elf --scenario press.ts
```

Scenarios can also set ADC voltages, exchange Ethernet frames and inject faults. They
can run several inputs at once, and use random numbers that repeat with the seed.

When a condition is not met, the exit code is 1, and mimop prints the time, the
condition, and the latest UART output and pin changes.

[Test firmware](https://github.com/sksat/mimop/blob/main/docs/testing.md#scenarios)
explains how to write them, and
[examples/scenarios](https://github.com/sksat/mimop/blob/main/examples/scenarios)
has more. The [browser version](#browser-version) edits and runs the same files.

## Documentation

| | |
|---|---|
| [Inspect and debug](https://github.com/sksat/mimop/blob/main/docs/debugging.md) | Traces, waveforms, GDB, probe-rs, coverage, profiles, saved states |
| [Test firmware](https://github.com/sksat/mimop/blob/main/docs/testing.md) | Assertions, `cargo test`, timed input, faults, TypeScript scenarios |
| [Connect to the outside](https://github.com/sksat/mimop/blob/main/docs/connecting.md) | UART, SPI and I2C devices, Ethernet |
| [Operating systems](https://github.com/sksat/mimop/blob/main/docs/operating-systems.md) | Embassy, FreeRTOS, Zephyr, Tock, F Prime, Hubris |
| [Board support](https://github.com/sksat/mimop/blob/main/docs/boards.md) | What is emulated on each board, and what is not |
| [Contributing](https://github.com/sksat/mimop/blob/main/CONTRIBUTING.md) | Development principles, setup, the checks CI runs, pull requests |
| [DESIGN.md](https://github.com/sksat/mimop/blob/main/DESIGN.md) | Architecture and specifications, in Japanese |

Report security issues as described in
[SECURITY.md](https://github.com/sksat/mimop/blob/main/SECURITY.md).

## License

[Mozilla Public License 2.0](https://github.com/sksat/mimop/blob/main/LICENSE).
[THIRD_PARTY_NOTICES.md](https://github.com/sksat/mimop/blob/main/THIRD_PARTY_NOTICES.md)
lists the third-party licenses.

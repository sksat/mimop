<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/sksat/mimop/main/assets/logo/mimop-readme-dark.svg">
    <img src="https://raw.githubusercontent.com/sksat/mimop/main/assets/logo/mimop-readme-light.svg" alt="mimop" width="327">
  </picture>
</h1>

[![CI](https://github.com/sksat/mimop/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sksat/mimop/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/mimop-cli.svg)](https://crates.io/crates/mimop-cli)
[![docs.rs](https://img.shields.io/docsrs/mimop)](https://docs.rs/mimop)
[![Browser: mimop.dev](https://img.shields.io/badge/browser-mimop.dev-blue.svg)](https://mimop.dev)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/sksat/mimop/blob/main/LICENSE)

English | [日本語](https://github.com/sksat/mimop/blob/main/README.ja.md)

mimop (*mimic* + *operation*) is a microcontroller emulator that runs firmware for
boards such as the Raspberry Pi Pico, Arduino UNO and STM32 Nucleo, on the command
line or in a browser. Besides the CPU, it emulates the chip's peripherals and the
LEDs and buttons on the board.

![A game runs on a Pico with a display and joysticks, then the board is switched to a Nucleo and a Zephyr shell answers commands](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/overview.gif)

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

Install the `mimop` command. This needs Rust 1.101 or later:

```sh
cargo install mimop-cli
```

For Linux, macOS (Apple silicon) and Windows there are also prebuilt binaries: use
`cargo binstall mimop-cli`, or download one from
[Releases](https://github.com/sksat/mimop/releases).

Then build a small Raspberry Pi Pico firmware and run it:

```sh
git clone https://github.com/sksat/mimop
cd mimop/examples/rp2040-rtt-hello
rustup target add thumbv6m-none-eabi
cargo build --release
mimop run target/thumbv6m-none-eabi/release/rp2040-rtt-hello --rtt --timeout 200ms
```

```text
Hello from mimop!
```

To run it without installing anything, open <https://mimop.dev>. See [Browser client](#browser-client).

## Boards

| Board | `--board` | MCU |
|---|---|---|
| Arduino UNO | `arduino-uno` | ATmega328P |
| Arduino Nano | `arduino-nano` | ATmega328P |
| Raspberry Pi Pico | `pico` | RP2040 |
| Raspberry Pi Pico 2 | `pico2` | RP2350 |
| Seeed Studio XIAO RP2040 | `xiao-rp2040` | RP2040 |
| Seeed Studio XIAO RP2350 | `xiao-rp2350` | RP2350 |
| Seeed Studio XIAO CH32X035 | `xiao-ch32x035` | CH32X035 |
| Seeed Studio XIAO nRF52840 | `xiao-nrf52840` | nRF52840 |
| ST Nucleo-G071RB | `nucleo-g071rb` | STM32G071 |
| Blue Pill | `blue-pill` | STM32F103 |
| ST Nucleo-F411RE | `nucleo-f411re` | STM32F411 |
| ST Nucleo-F446RE | `nucleo-f446re` | STM32F446 |
| ST Nucleo-L476RG | `nucleo-l476rg` | STM32L476 |
| ST Nucleo-H743ZI2 | `nucleo-h743zi2` | STM32H743 |
| ST Nucleo-H753ZI | `nucleo-h753zi` | STM32H753 |
| Nordic nRF52840 DK | `nrf52840-dk` | nRF52840 |
| nRF52840 Dongle | `nrf52840-dongle` | nRF52840 |

For pinouts, LEDs, buttons and serial ports, see
[Boards](https://github.com/sksat/mimop/blob/main/docs/boards.md).
Other boards with these MCUs can be [defined in TOML or Rust](https://github.com/sksat/mimop/blob/main/docs/boards/custom.md).

## MCU features

<!-- support:begin matrix -->
| | ATmega328P | RP2040 | RP2350 | STM32 G071 | STM32 F103 | STM32 F411 / F446 | STM32 L476 | STM32 H743 / H753 | CH32X035 | nRF52840 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| CPU | AVR | 2× Cortex-M0+ | 2× Cortex-M33<br>2× Hazard3 | Cortex-M0+ | Cortex-M3 | Cortex-M4F | Cortex-M4F | Cortex-M7 | QingKe V4C | Cortex-M4F |
| Instruction set | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| DSP instructions | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · | ✅ |
| FPU | · | · | ✅ | · | · | ✅ | ✅ | ✅ | · | ✅ |
| Cycle counter (DWT) | · | · | ✅ | · | ✅ | ✅ | ✅ | ✅ | · | ✅ |
| MPU | · | ✅ | ✅ | ✅ | · | ✅ | ✅ | ✅ | · | ✅ |
| TrustZone | · | · | ✅ | · | · | · | · | · | · | · |
| GPIO | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| [SPI][support-connecting-spi-and-i2c-components] | ✅ | ✅ | ✅ | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | ✅ | ✅ |
| I2S | · | · | · | [🟡][support-stm32-serial-interfaces] | · | [🟡][support-stm32-serial-interfaces] | · | [🟡][support-stm32-serial-interfaces] | · | ✅ |
| [I2C][support-connecting-spi-and-i2c-components] | [🟡][support-atmega328p-supported-functions] | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Timer / PWM | ✅ | ✅ | ✅ | ✅ | ✅ | [✅ / 🟡][support-stm32-timers-and-watchdogs] | ✅ | [🟡][support-stm32-timers-and-watchdogs] | ✅ | ✅ |
| ADC | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| DAC | · | · | · | ✅ | · | · / ✅ | ✅ | ✅ | · | · |
| Comparator, op-amp | ✅ | · | · | ✅ | · | · | ✅ | ✅ | ✅ | ✅ |
| RAMECC | · | · | · | · | · | · | · | [🟡][support-stm32-dma-memory-and-other-peripherals] | · | · |
| RTC | · | ✅ | · | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | · | · |
| RTC backup registers | · | · | · | ✅ | ✅ | ✅ | ✅ | ✅ | · | · |
| CRC unit | · | · | · | ✅ | ✅ | ✅ | ✅ | ✅ | · | · |
| DMA | · | ✅ | ✅ | [🟡][support-stm32-dma-memory-and-other-peripherals] | ✅ | [🟡][support-stm32-dma-memory-and-other-peripherals] | ✅ | [🟡][support-stm32-dma-memory-and-other-peripherals] | ✅ | [🟡][support-nrf52840-supported-functions] |
| PIO | · | ✅ | ✅ | · | · | · | · | · | ✅ | · |
| Ethernet | · | · | · | · | · | · | · | [🟡][support-stm32-serial-interfaces] | · | · |
| CAN | · | · | · | · | ✅ | · / ✅ | ✅ | ✅ | · | · |
| External memory (QUADSPI, FMC) | · | · | · | · | · | [· / 🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | · | [🟡][support-nrf52840-supported-functions] |
| SDIO / SDMMC | · | · | · | · | · | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | · | · |
| Camera and display (DCMI, LTDC, LCD) | · | · | · | · | · | [· / 🟡][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | · | · |
| Radio (BLE, BLE Coded, Nordic, IEEE 802.15.4) | · | · | · | · | · | · | · | · | · | [🟡][support-nrf52840-supported-functions] |
| Flash controller | ✅ | ✅ | ✅ | [🟡][support-stm32-flash] | [🟡][support-stm32-flash] | [🟡][support-stm32-flash] | [🟡][support-stm32-flash] | [🟡][support-stm32-flash] | ✅ | ✅ |
| Watchdog | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Deep sleep | ✅ | ✅ | [🟡][support-raspberry-pi-deep-sleep] | [🟡][support-mcu-sleep-modes] | [🟡][support-mcu-sleep-modes] | [🟡][support-mcu-sleep-modes] | [🟡][support-mcu-sleep-modes] | [🟡][support-mcu-sleep-modes] | ✅ | ✅ |
| USB device | · | [🟡][support-raspberry-pi-usb-device] | [🟡][support-raspberry-pi-usb-device] | · | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | [🟡][support-stm32-serial-interfaces] | ✅ | ✅ |
| USB host | · | ✅ | ✅ | · | · | [❌][support-stm32-serial-interfaces] | [❌][support-stm32-serial-interfaces] | [❌][support-stm32-serial-interfaces] | ✅ | · |
| USB PD | · | · | · | [❌][support-stm32-dma-memory-and-other-peripherals] | · | · | · | · | ✅ | · |
| GDB | ✅ | ✅ | [🟡][support-raspberry-pi-other-peripherals] | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| probe-rs | · | ✅ | [🟡][support-rp2350-risc-v] | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | [🟡][support-nrf52840-supported-functions] |
| Trace (ITM, ETM) | · | · | [🟡][support-raspberry-pi-other-peripherals] | · | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | · | [🟡][support-nrf52840-supported-functions] |
| Chip revision selection | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | · | ❌ |
| Errata | ✅ | 🟡 | 🟡 | ❌ | ❌ | ❌ | ❌ | ❌ | · | ❌ |
| Other functions | [🟡][support-atmega328p-supported-functions] | [🟡][support-raspberry-pi-other-peripherals] | [🟡][support-raspberry-pi-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [❌][support-stm32-dma-memory-and-other-peripherals] | [❌ / 🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | [🟡][support-stm32-dma-memory-and-other-peripherals] | ✅ | [🟡][support-nrf52840-supported-functions] |
<!-- support:end -->

On CH32X035 the PIO row covers [PIOC][mcu-ch32x035].

On STM32, [timer coverage by instance][mcu-timer-gaps] lists
the connected break and USB frame sources and the remaining routing gaps.

On RP2040 and RP2350, use [`--xip-cache-exact`][mcu-xip] for flash transfer timing and cache counters.
`--fixed-sys-clock` keeps `clk_sys` at 125 or 150 MHz, which runs overclocked firmware faster.

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this MCU

The last row sums up the functions without a row of their own, such as the boot ROM, security and
power supervision.

probe-rs itself does not support AVR; use avr-gdb for the Arduino UNO and Nano. It supports `watch`, `rwatch` and `awatch` on data memory. The [debugging guide](https://github.com/sksat/mimop/blob/main/docs/debugging.md) has the commands for each MCU.

Deep sleep modes stop clocks or cut power. Examples include Stop and Standby on
the STM32, and SLEEP and DORMANT on the RP2040 and RP2350.

For what exactly is missing in each MCU, see
[MCU support](https://github.com/sksat/mimop/blob/main/docs/mcu.md).

### Chip revisions and errata

Use `mimop errata --board pico2` to list the revisions and packages available on a board.

| MCU | `--revision` | Default |
|---|---|---|
| ATmega328P | `a`, `b`, `d` | D (PDIP28) |
| RP2040 | `b0`, `b1`, `b2` | B2 |
| RP2350 | `a2`, `a3`, `a4` | A4 |

mimop reproduces the errata of the selected revision.
[Errata](https://github.com/sksat/mimop/blob/main/docs/mcu.md#errata) lists them for each MCU
with what is still missing, as does `mimop errata`. `--errata` turns single ones on or off,
except for those of the boot ROM, which depend on the ROM that runs.

```sh
mimop errata --board pico2
mimop run fw.elf --board pico2 --revision a2 --errata RP2350-E2=off
```

## Running real-world applications

Operating systems and frameworks tested on each board:

| `--board` | Embassy | FreeRTOS | Zephyr 4.5 | Tock 2.3 | F Prime (Zephyr) | Hubris | C2A |
|---|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| `pico` | ✅ | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ |
| `xiao-rp2040` | ❔ | ❔ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `pico2` | ✅ | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ |
| `xiao-rp2350` | ❔ | ❔ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `blue-pill` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-g071rb` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-f411re` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-f446re` | ✅ | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ |
| `nucleo-l476rg` | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ | ❔ |
| `nucleo-h743zi2` | ✅ | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| `nucleo-h753zi` | ✅ | ❔ | ✅ | ❔ | ❔ | ✅ | ✅ |
| `xiao-ch32x035` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |
| `nrf52840-dk` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |
| `nrf52840-dongle` | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |
| `xiao-nrf52840` | ✅ | ❔ | ❔ | ❔ | ❔ | ❔ | ❔ |

✅ tested, ❔ not tried yet

On the Pico, [pico-boot](https://github.com/sksat/pico-boot) supports firmware updates over USB CDC,
including A/B trial boots, confirmation and watchdog rollback.

On the Pico, Tock was tested with its console moved from USB to UART0.

C2A DevTools sends commands to [C2A](https://github.com/arkedge/c2a-core), a framework for the flight
software of satellites, on an emulated NUCLEO-H753ZI. C2A counts them (`CMD: GS`) and returns telemetry:

![C2A DevTools beside mimop: two commands are sent, the counter of C2A in the terminal goes up, and the telemetry values appear in DevTools](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/c2a.gif)

The F Prime ground system (GDS) sends a command to F Prime on an emulated Pico 2.
mimop shows the bytes on its UART:

![The GDS page beside mimop: a command is sent and appears in the terminal, then its events and the telemetry values appear in the GDS](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/fprime.gif)

[Running real-world applications](https://github.com/sksat/mimop/blob/main/docs/running-applications.md) explains how to
build and run applications for Zephyr, F Prime, C2A and Hubris.

## Speed

| Board | What the firmware does | Native | Browser |
|---|---|--:|--:|
| Arduino UNO (16 MHz) | Blinks with a busy-wait delay | 29x | 15x |
| Pico (125 MHz) | Waits for input in the Zephyr shell | 100x | 76x |
| | Runs Zephyr's dining philosophers sample | 5.2x | 3.4x |
| | Drives WS2812 LEDs with PIO and DMA | 1.5x | 1.2x |
| | Computes on both cores, never sleeping | 1.1x | 0.7x |
| | Polls a UART in a loop | 0.5x | 0.3x |
| Pico 2 (150 MHz) | Runs FreeRTOS tasks that use 10% of the CPU | 13x | 10x |
| | Computes on both cores, never sleeping | 0.7x | 0.6x |
| Nucleo-F411RE (16 MHz) | Blinks, sleeping in between | 370x | 220x |
| Nucleo-H743ZI2 (64 MHz) | Waits for Ethernet frames | 49x | 25x |
| | Computes on one core, never sleeping | 3.4x | 2.4x |
| Nucleo-H753ZI (400 MHz) | Runs the C2A flight software | 17x | 5.8x |

1x is real time. Firmware that sleeps runs much faster than that, because mimop
skips to the next event. For firmware that computes all the time, the number
depends on the clock it sets: twice the clock gives half the number.

Measured with
[`perf/speed.mjs`](https://github.com/sksat/mimop/blob/main/perf/speed.mjs) on a
Ryzen 7 7840U laptop, with Chromium 145 as the browser.

## Browser client

In the browser client at <https://mimop.dev> you run firmware while you operate the
buttons and pins of the board and the components connected to it, and watch the terminal,
the registers and the memory. It supports the same boards as the CLI. The emulator runs in
the page as WebAssembly, and the firmware you open is not uploaded anywhere.

![A Pico with a display and two joysticks wired to it runs a game picked from a menu](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/browser.gif)

- **Project.** Choose a game console or another project under **Sample projects**.
- **Firmware.** Open your own ELF, or pick a sample. The samples include Embassy,
  FreeRTOS and a Zephyr shell that you can type into.
- **Board.** The LEDs show their state. Click a button or a pin to change its
  level, and set the voltage of an ADC input with a slider.
- **Components.** Wire displays, buttons, joysticks, memories and others to the pins.
  Which ones are available depends on the MCU; see
  [the details](https://github.com/sksat/mimop/blob/main/docs/connecting.md#spi-and-i2c-components).
- **USB serial.** On [supported boards](https://github.com/sksat/mimop/blob/main/docs/connecting.md#usb-serial-port),
  click the USB connector to plug in a virtual cable, and use the serial port of the
  firmware from the terminal.
- **Ethernet.** On boards with Ethernet, click the connector to plug or unplug the
  cable, and save the frames as a pcap file.
- **Scenarios.** Turn the inputs you made by hand into a scenario, which the CLI
  can run too.
- **Sharing.** A link can carry the board, the firmware, the scenario and the
  paused state. An ELF of your own has to be small enough to fit in the link.

GDB, probe-rs and waveform files are available only on the command line.

`mimop serve` opens the same client with the emulator running natively, which is
faster than in the page:

```sh
mimop serve fw.elf --board pico
```

[Browser client](https://github.com/sksat/mimop/blob/main/docs/browser.md) explains the client, `mimop serve` and how to
watch a run of `mimop run` in the browser.

## CLI usage

```sh
# Print UART output for one virtual second on a Pico (125 MHz)
mimop run fw.elf --board pico --timeout 1s

# Record a pin and UART 0 as a waveform
mimop run fw.elf --vcd out.vcd --vcd-signals 'gpio25,uart0.*' --timeout 100ms

# Talk to the firmware from a serial terminal
mimop run fw.elf --uart 0=pty:/tmp/board

# Watch and operate the board in a browser
mimop run fw.elf --board pico --web
```

`--timeout` sets when the run ends, in one of two forms:

| Form | Examples |
|---|---|
| Virtual time since the start | `200ms`, `1.5s` |
| Clock cycles since reset | `100000tick` |

The default is `100000tick`, which is under 1 ms on a Pico. Firmware can be ELF,
UF2, Intel HEX or a raw binary (the STM32 boards take ELF only).

The Zephyr shell in a serial terminal:

![picocom connects to the emulated UART, and the Zephyr shell answers commands](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/zephyr-shell.gif)

## Connecting a debugger

`--gdb` waits for GDB:

```sh
mimop run fw.elf --gdb 1234

# in another terminal
gdb-multiarch fw.elf -ex 'target remote :1234'
```

`--probe-port` waits for probe-rs. `probe-rs run` then programs the flash of the
emulated board, runs the firmware and prints its defmt log:

```sh
mimop run fw.elf --board nucleo-h743zi2 --probe-port 2345

# in another terminal
probe-rs run --probe 20b7:9db1:tcp:127.0.0.1:2345 --chip STM32H743ZITx fw.elf
```

![probe-rs erases and programs the emulated board, then prints the defmt log of the firmware](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/probe-rs.gif)

[Inspect and debug](https://github.com/sksat/mimop/blob/main/docs/debugging.md) covers the chip name of each board, watchpoints,
humility, coverage and profiles.

## Saving and restoring state

mimop can save the whole board, including flash, RAM and peripherals, and continue from
there later. Save once after a slow boot, and start every experiment from that point:

```sh
mimop run fw.elf --timeout 2s --save-state booted.state
mimop run --load-state booted.state --timeout 200ms
```

The same state always continues in the same way, so a state saved just before a failure
reproduces it. In the browser, Share saves a snapshot, Firmware opens it, and a link can
carry one. [Save and restore](https://github.com/sksat/mimop/blob/main/docs/debugging.md#save-and-restore) has the details.

## Scenarios

Test scenarios are written in TypeScript. They wait for UART output or a pin change,
give the next input and check the results. This one waits for `ready` on the UART,
presses a button (GPIO2), and expects the LED (GPIO25) and the line `pressed` within
100 ms:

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

When a condition is not met, the exit code is 1, and mimop prints the time, the
condition, and the latest UART output and pin changes.

A scenario can also cause faults on purpose, to test how the firmware handles errors
(fault injection):

```ts
s.fault.uartRxError(0, "A", "framing");  // a UART receive error
s.fault.sramXor(0x20000100, 0x04);       // a flipped bit in RAM
s.fault.dmaBusError(0, "read");          // a bus error on a busy DMA channel
s.fault.watchdogReset();                 // a watchdog reset
```

The available faults depend on the board; `mimop faults --board pico` lists them.
[fault_watchdog.ts](https://github.com/sksat/mimop/blob/main/examples/scenarios/fault_watchdog.ts)
resets a Pico through the watchdog and checks that the firmware recovers.

[Test firmware](https://github.com/sksat/mimop/blob/main/docs/testing.md#scenarios)
explains how to write them, and
[examples/scenarios](https://github.com/sksat/mimop/blob/main/examples/scenarios)
has more. The [browser client](#browser-client) edits and runs the same files.

## Recording and viewing waveforms

`--vcd` records pins, UART lines and other signals for GTKWave or PulseView. This is the
scenario above:

```sh
mimop run fw.elf --scenario press.ts --vcd out.vcd --vcd-signals 'gpio2,gpio25,uart0.*'
gtkwave out.vcd
```

![GTKWave shows gpio2 and gpio25 rising after the first UART line, and a second line after that](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/waveform.png)

`ready` ends at about 0.5 ms on `uart0_tx`. The button on `gpio2` and the LED on `gpio25`
then rise, and `pressed` follows.

## Using mimop as a Rust library

Add `mimop` and the crate for your board to your program. For a Raspberry Pi Pico:

```sh
cargo add mimop mimop-pico
```

```rust
use mimop::{Emulator, scenario::uart};
use std::time::Duration;

let mut emu = Emulator::new(mimop_pico::Pico::new)?;
emu.load_firmware(&std::fs::read("fw.elf")?)?;
emu.run(|s| async move {
    s.wait(uart(0).line("ready")).within(Duration::from_millis(10)).await?;
    s.gpio(2)?.set(true)?;
    s.wait(uart(0).line("pressed")).within(Duration::from_millis(10)).await?;
    Ok(())
})?;
assert_eq!(emu.led_on(), Some(true));
```

[Test from Rust](https://github.com/sksat/mimop/blob/main/docs/testing.md#test-from-rust) has the
setup and the other methods.
You can also connect [SPI and I2C components written in Rust](https://github.com/sksat/mimop/blob/main/docs/connecting.md#components-written-in-rust).

## Projects

A project keeps the firmware, the board, the components wired to it and a scenario in one
directory. `mimop.toml` describes them:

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

```sh
mimop run my-project
```

A project can also hold several boards and the wires and network cables between them. Here two Picos
talk over UART, then two Nucleo-H743ZI2 over Ethernet:

![Two Picos exchange messages over UART wires, then two Nucleo boards exchange UDP packets over an Ethernet cable. Each board has its own terminal](https://raw.githubusercontent.com/sksat/mimop/main/assets/demo/boards.gif)

The browser client saves and opens projects too. See
[Projects](https://github.com/sksat/mimop/blob/main/docs/projects.md).

## Documentation

These documents are also at [mimop.dev/docs](https://mimop.dev/docs/), with search.

| | |
|---|---|
| [Browser client](https://github.com/sksat/mimop/blob/main/docs/browser.md) | The screen, `mimop serve`, sharing |
| [Inspect and debug](https://github.com/sksat/mimop/blob/main/docs/debugging.md) | Traces, GDB, probe-rs, coverage, profiles, saved states, boot ROMs |
| [Test firmware](https://github.com/sksat/mimop/blob/main/docs/testing.md) | Assertions, `cargo test`, Rust programs, timed input, faults, TypeScript scenarios |
| [Connect to the outside](https://github.com/sksat/mimop/blob/main/docs/connecting.md) | UART, components, I2C targets, USB serial, Ethernet |
| [AI coding agents](https://github.com/sksat/mimop/blob/main/docs/agents.md) | Text for `AGENTS.md`, commands by task, the documentation as Markdown |
| [Projects](https://github.com/sksat/mimop/blob/main/docs/projects.md) | The keys of `mimop.toml` |
| [Running real-world applications](https://github.com/sksat/mimop/blob/main/docs/running-applications.md) | Zephyr, F Prime with its ground system, C2A, Hubris with its debugger |
| [Boards](https://github.com/sksat/mimop/blob/main/docs/boards.md) | Pinouts, LEDs, buttons, serial ports |
| [MCU support](https://github.com/sksat/mimop/blob/main/docs/mcu.md) | Limits of each MCU and peripheral |
| [Contributing](https://github.com/sksat/mimop/blob/main/CONTRIBUTING.md) | Development principles, setup, the checks CI runs, pull requests |
| [DESIGN.md](https://github.com/sksat/mimop/blob/main/DESIGN.md) | Architecture and specifications, in Japanese |
| [@sksat/mimop-component-view](https://www.npmjs.com/package/@sksat/mimop-component-view) | React components that draw the boards and the components wired to them |

Report security issues as described in
[SECURITY.md](https://github.com/sksat/mimop/blob/main/SECURITY.md).

## License

[Mozilla Public License 2.0](https://github.com/sksat/mimop/blob/main/LICENSE).
[THIRD_PARTY_NOTICES.md](https://github.com/sksat/mimop/blob/main/THIRD_PARTY_NOTICES.md)
lists the third-party licenses. A prebuilt binary prints those of the software in it with
`mimop --license-notice`.

[mcu-ch32x035]: https://github.com/sksat/mimop/blob/main/docs/mcu/ch32x035.md
[mcu-xip]: https://github.com/sksat/mimop/blob/main/docs/mcu/raspberry-pi.md#flash-controller-and-xip
[mcu-timer-gaps]: https://github.com/sksat/mimop/blob/main/docs/mcu/stm32.md#timer-gaps-by-instance
<!-- support:begin links -->
[support-atmega328p-supported-functions]: https://github.com/sksat/mimop/blob/main/docs/mcu/atmega328p.md#supported-functions
[support-connecting-spi-and-i2c-components]: https://github.com/sksat/mimop/blob/main/docs/connecting.md#spi-and-i2c-components
[support-mcu-sleep-modes]: https://github.com/sksat/mimop/blob/main/docs/mcu.md#sleep-modes
[support-nrf52840-supported-functions]: https://github.com/sksat/mimop/blob/main/docs/mcu/nrf52840.md#supported-functions
[support-raspberry-pi-deep-sleep]: https://github.com/sksat/mimop/blob/main/docs/mcu/raspberry-pi.md#deep-sleep
[support-raspberry-pi-other-peripherals]: https://github.com/sksat/mimop/blob/main/docs/mcu/raspberry-pi.md#other-peripherals
[support-raspberry-pi-usb-device]: https://github.com/sksat/mimop/blob/main/docs/mcu/raspberry-pi.md#usb-device
[support-rp2350-risc-v]: https://github.com/sksat/mimop/blob/main/docs/mcu/rp2350.md#risc-v
[support-stm32-dma-memory-and-other-peripherals]: https://github.com/sksat/mimop/blob/main/docs/mcu/stm32.md#dma-memory-and-other-peripherals
[support-stm32-flash]: https://github.com/sksat/mimop/blob/main/docs/mcu/stm32.md#flash
[support-stm32-serial-interfaces]: https://github.com/sksat/mimop/blob/main/docs/mcu/stm32.md#serial-interfaces
[support-stm32-timers-and-watchdogs]: https://github.com/sksat/mimop/blob/main/docs/mcu/stm32.md#timers-and-watchdogs
<!-- support:end -->

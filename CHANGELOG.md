# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is 0.x, a minor version bump (0.1 → 0.2) may contain
breaking changes to the library crates' APIs and to the CLI.

All crates in the workspace share one version and are released together.

## [Unreleased]

- CH32X035: one-pulse timers, external clocks, filtered inputs and pin-triggered slave modes,
  plus TIM1/2 cascades, down-counting, centre alignment, repetition, quadrature input,
  complementary PWM, dead time, break input, locks and DMA requests. DMA1 supports
  memory copies, timer-driven GPIO transfers and independent 8-, 16- and 32-bit transfer widths. ADC1 adds
  regular and injected scans, continuous and discontinuous modes, hardware
  triggers and analog watchdog interrupts and resets. SPI1 supports slave transfers and hardware NSS.
  I2C1 adds slave mode, 10-bit address sequences, general call and PEC with either POS setting.
  USART1–4 add synchronous clocks, half duplex, fractional stop bits,
  CTS/RTS, break detection, mute, smart-card timing and IrDA logic levels.
  Flash adds sector erase, option bytes, hardware watchdog startup and write protection.
  Stop and Standby retain state and support EXTI and timer wakeup.
  USBFS adds shared EP4, isochronous packets and remote wake signalling.

- Debugging now covers the ATmega328P with avr-gdb, RP2350 Hazard3 and CH32X035
  with GDB, and nRF52840 with GDB, LLDB and probe-rs. RISC-V probe access is experimental.
- nRF52840: SPIS and TWIS for wired and host transactions, EasyDMA array lists,
  TWIM clock stretching, SPIM3 hardware CSN and DCX, and UART frame timing.
  Saved states now use schema 6.
- ATmega328P: PWM and compare output pins, external T0 and T1 clocks, all ADC trigger
  sources, and asynchronous Timer2 with `--timer2-clock`. TWI masters arbitrate
  simultaneous transfers. Clock fuses and CLKPR control timing, including
  reset and sleep recovery. UNO saved states use schema 7.
- RP2040 and RP2350: UART flow control, SPI slave mode, TI and Microwire frames, and the
  SPI receive timeout. Scenarios can act as an SPI master with `s.spi()`.
  I2C: 10-bit addresses, general calls, START bytes, several masters on one bus, and
  clock stretching by targets written in Rust. PIO supports sticky pin writes
  and inline output enable.
  SLEEP stops the peripheral clocks that firmware selects, including SPI, I2C and USB.
  Saved states have a new format.
- STM32: SPI slave mode, half-duplex, receive-only and transmit-only modes, and the
  hardware CRC. The H743 and H753 also send their underrun patterns.
  I2C adds slave mode, 10-bit addresses, arbitration, general calls, SMBus and PEC.
  Scenarios can drive a slave with `s.i2c()`. G0, L4 and H7 support wake-up on an
  I2C address match. USART adds RTS/CTS, half-duplex, synchronous clocks, LIN
  breaks, IrDA pulses and smartcard timing on F1 and F4, external clock input
  on supported v2 instances, and USART3 and USART4 on G071.
  Saved states have a new format.
- STM32H743 and H753: the software lock of the DWT (`DWT_LAR`, `DWT_LSR`).

## [0.1.0] - 2026-12-31

The first release. mimop runs microcontroller firmware on the command line and in a
browser, and emulates the peripherals of the chip and the LEDs and buttons on the board.

### Boards and MCUs

- 15 boards: Arduino UNO; Raspberry Pi Pico and Pico 2; Seeed Studio XIAO RP2040, RP2350,
  CH32X035 and nRF52840; nRF52840 DK; Blue Pill; and ST Nucleo-G071RB, F411RE, F446RE,
  L476RG, H743ZI2 and H753ZI.
- CPUs: AVR, Cortex-M0+, M3, M4F, M7 and M33, and RISC-V (Hazard3 on RP2350 and
  QingKe V4C on CH32X035). Both cores of RP2040 and RP2350 run.
- GPIO, UART, SPI, I2C, timers with PWM, ADC and interrupts on every MCU. DMA, PIO, RTC,
  watchdogs, flash programming, deep sleep, USB device and Ethernet where the MCU has them.
  Some of these are partial:
  [MCU support](https://github.com/sksat/mimop/blob/main/docs/mcu.md) lists what is missing.
- Firmware that uses a feature mimop does not emulate stops with a message that names it.
- Chip revisions and errata of RP2040 and RP2350, with `--revision` and `--errata`.
- Tested with Embassy, FreeRTOS, Zephyr, Tock, Hubris, F Prime and C2A.

### Running firmware

- `mimop run` runs ELF, UF2, Intel HEX and raw binary files for a given virtual time.
- `mimop check` checks registers, memory, UART output and other values against
  assertions, for CI. `mimop test-runner` runs embedded tests from `cargo test`.
- UART output, semihosting, RTT and defmt logs.
- `--uart` connects a UART to a serial terminal or another program, and `--usb` the USB
  serial port of the firmware.
- Ethernet on Nucleo-H743ZI2 and H753ZI, with frames read from and written to pcap files.
- Displays, buttons, joysticks, SPI flash and I2C EEPROM connected with `--component`.
- Projects (`mimop.toml`) that keep the board, firmware, components and scenario together.

### Debugging

- GDB with `--gdb`, and probe-rs with `--probe-port`, including flash programming.
- Waveforms of pins and UART lines (VCD), code coverage and profiles.
- Saved states: save the whole board and continue from there later.
- Recorded inputs: the same firmware with the same inputs gives the same result every time.

### Scenarios

- Tests in TypeScript or Rust that wait for UART output or pin changes, give the next input
  and check the result in virtual time.
- Fault injection: UART errors, flipped bits in RAM, DMA bus errors and watchdog resets,
  depending on the board.

### Browser client

- <https://mimop.dev> runs firmware in the page, with samples and sample projects.
- Operate the board by its buttons, pins and connectors, wire components to it, and use the
  terminal, the scenario editor, the memory view and the registers.
- Share the board, firmware, scenario and paused state as a link.
- `mimop serve` opens the same client with a native emulator, and `mimop run --web` shows
  a run in the browser.

### Libraries

- `mimop` runs firmware from Rust programs and tests. Each board has its own crate, and
  boards and components can be added outside this repository.
- `@sksat/mimop-component-view` draws the boards and components in React.

[0.1.0]: https://github.com/sksat/mimop/releases/tag/v0.1.0

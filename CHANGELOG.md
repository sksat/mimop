# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is 0.x, a minor version bump (0.1 → 0.2) may contain
breaking changes to the library crates' APIs and to the CLI.

All crates in the workspace share one version and are released together.

## [0.1.0] - Unreleased

The first release. mimop runs microcontroller firmware on the command line and in a
browser, and emulates the peripherals of the chip and the LEDs and buttons on the board.

- **Boards.** Arduino UNO, Raspberry Pi Pico and Pico 2, Seeed Studio XIAO (RP2040,
  RP2350, CH32X035 and nRF52840), nRF52840 DK, Blue Pill, and ST Nucleo (G071RB, F411RE,
  F446RE, L476RG, H743ZI2 and H753ZI). [Supported features of each MCU](https://github.com/sksat/mimop/blob/main/docs/mcu.md)
- **Command line.** `mimop run` runs an ELF, UF2 or raw binary, and `mimop check` tests it
  against assertions in CI.
- **Browser.** Operate the board, wire displays, buttons and memories to its pins, and
  use a terminal at <https://mimop.dev>, or start the same page with `mimop serve`.
- **Debugging.** Connect GDB or probe-rs, read RTT and defmt logs, and record pins as
  waveforms (VCD).
- **Scenarios.** Write tests in TypeScript or Rust that press buttons, send UART data,
  inject faults and wait for events in virtual time.
- **Repeatable runs.** Record the inputs of a run and replay them, or save the state and
  continue from it later.
- **Connections.** Connect the UART to other programs, use the USB serial port of the
  firmware, and exchange Ethernet frames on the Nucleo-H743ZI2 and H753ZI.
- **Libraries.** Use the emulator from Rust, or implement your own board, with the `mimop`
  crate. `@sksat/mimop-component-view` draws the boards and components in React.

[0.1.0]: https://github.com/sksat/mimop/releases/tag/v0.1.0

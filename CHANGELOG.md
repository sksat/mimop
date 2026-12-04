# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the version is 0.x, a minor version bump (0.1 → 0.2) may contain
breaking changes to the library crates' APIs and to the CLI.

All crates in the workspace share one version and are released together.

## [Unreleased]

### Added

- RP2040 WATCHDOG timeout and forced resets, scratch-vector boot, RP2040-E1 erratum, and RUN-pin reset input on Pico and XIAO RP2040.
- Warm reset input for TypeScript and Rust scenarios.
- Arm semihosting Cargo runner, `run`/`check --semihosting`, and on-target test examples.
- TypeScript scenarios through CLI `--scenario`, backed by the unpublished
  `essiun-scenario` crate.
- `essiun-cortex-m`: shared Cortex-M CPU cores. It holds the ARMv6-M
  (Cortex-M0+) state, decoder, decode cache and executor, generic over a
  static `V6mProfile`; exception entry / return, NVIC and the fused loops stay
  in the SoC crates.

### Changed

- `essiun_rp2040::cpu::{state, decode, decode_cache, execute}` now re-export
  `essiun_cortex_m::v6m`; `CpuState`, `Registers` and `Apsr` are aliases of
  the generic types for the Cortex-M0+ profile. Existing paths keep working.

## [0.1.0] - Unreleased

Initial public release.

### Added

- **RP2040 emulation** (`essiun-rp2040`): dual Cortex-M0+ (ARMv6-M), NVIC,
  SIO with inter-core FIFO and spinlocks, core1 boot-ROM launch handshake,
  UART, SPI, I2C, TIMER, PWM, ADC, RTC, DMA with DREQ pacing, and PIO.
  `SVC` is not executed yet and faults halt the emulator instead of entering
  HardFault.
- **RP2350 emulation** (`essiun-rp2350`), ARM configuration only: dual
  Cortex-M33 with Thumb-2, DSP extension and single-precision FPU, the
  ARMv8-M exception model (faults, NMI, SysTick, BASEPRI/FAULTMASK, WFI/WFE),
  global exclusive monitor, SIO, IO_BANK0, UART0/1, TIMER0/1, 16-channel DMA,
  PIO state machines (RP2040 instruction set with FIFOs, side-set and DMA
  pacing), HSTX raw path, and the GPIO / RCP / DCP (subset) coprocessors.
  Hazard3 RISC-V cores, the RP2350-only PIO features, TrustZone and MPU are
  not implemented yet.
- **ATmega328P emulation** (`essiun-atmega328p`): AVR CPU, GPIO, USART0,
  Timer0/1/2, ADC, SPI, TWI, EEPROM, external and pin-change interrupts,
  analog comparator, and watchdog.
- **Board profiles**: Raspberry Pi Pico, Raspberry Pi Pico 2, Seeeduino XIAO
  RP2040, Seeeduino XIAO RP2350, and Arduino UNO.
- **External circuit model** (`essiun-circuit`): GPIO connection graph with
  LED and push-button devices.
- **`essiun` crate**: library facade re-exporting the SoC, board and circuit crates, plus the CLI (binary `essiun`): `run` and `check` subcommands, ELF /
  raw binary / UF2 / Intel HEX input, instruction traces, a register / memory
  assertion DSL with TOML fixtures, and, for RP2040 boards, a GDB remote
  protocol server, SEGGER RTT and defmt log decoding, and a Black Magic
  Probe–compatible remote server for `probe-rs`.
- **Web version**: React + Vite UI on top of the `essiun-wasm` bindings,
  deployed to <https://sksat.github.io/essiun/>, with links to the source
  and to the third-party license notices.
- Prebuilt `essiun` binaries on GitHub Releases, each shipping
  `THIRD-PARTY-LICENSES.txt` for the Rust crates linked into it.
- Deterministic virtual-time scheduling throughout, so runs are reproducible.

[Unreleased]: https://github.com/sksat/essiun/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/sksat/essiun/releases/tag/v0.1.0

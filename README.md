# essiun

A browser-based, multi-architecture microcontroller emulator written in Rust and
compiled to WebAssembly.

essiun emulates real microcontroller boards at the instruction level, with a
deterministic virtual-time model that makes execution reproducible and replayable.
It runs both as a native CLI (for firmware execution, debugging, and CI test
automation) and in the browser via WebAssembly.

> The design document, [DESIGN.md](DESIGN.md), is written in Japanese and is the
> primary source of truth for architecture and specifications.

## Supported targets

| SoC | Architecture | Boards |
|---|---|---|
| RP2040 | dual Cortex-M0+ | Raspberry Pi Pico, Seeeduino XIAO RP2040 |
| RP2350 | Cortex-M33 / Hazard3 (RISC-V) | Raspberry Pi Pico 2, Seeeduino XIAO RP2350 |
| ATmega328P | AVR | Arduino UNO |

## Design principles

- **TDD-first, specification-driven** — tests and specifications are built before
  implementation; tests define correctness.
- **Correctness over performance** — determinism and instruction-level correctness
  come first; cycle-perfect optimization and JIT are deferred.
- **Virtual time** — all timing uses virtual time, not wall-clock, enabling
  deterministic execution and replay.

## Install

```sh
cargo install essiun-cli
```

This installs the `essiun` binary.

## CLI usage

```sh
# Run firmware and see UART output
essiun run firmware.elf --verbose --timeout 200000000

# Step-by-step trace
essiun run firmware.elf --trace --steps 100

# Select a target board (default: pico)
essiun run firmware.elf --board arduino-uno

# CI assertion check
essiun check firmware.elf --timeout 200000000 \
    --assert 'r0 == 42' --expect-no-halt

# Or drive assertions from a TOML fixture
essiun check firmware.elf --fixture path/to/fixture.toml
```

ELF, raw binary (`--load-addr`), and UF2 input formats are supported.

## Building from source

```sh
cargo build --release
cargo test
```

Code-quality gates run before every commit:

```sh
cargo fmt
cargo clippy
cargo deny check   # license / supply-chain audit
```

## Workspace layout

| Crate | Description |
|---|---|
| `essiun-core` | Architecture-agnostic emulation core (scheduler, bus fabric, board API) |
| `essiun-peripheral-ip` | Reusable peripheral IP models (PL011 UART, PL022 SSP, DW_apb_i2c) |
| `essiun-circuit` | External circuit / GPIO connection graph |
| `essiun-rp-common` | Shared RP2040/RP2350 support |
| `essiun-rp2040` / `essiun-rp2350` / `essiun-atmega328p` | SoC emulators |
| `essiun-rp-pico` / `essiun-rp-pico2` / `essiun-xiao-rp2040` / `essiun-xiao-rp2350` / `essiun-arduino-uno` | Board profiles |
| `essiun-cli` | Command-line runner, debugger, and test harness |
| `essiun-testkit` | Shared test helpers and fixtures |
| `essiun-wasm` | WebAssembly / browser bindings (not published to crates.io) |

## License

Licensed under the [Mozilla Public License 2.0](LICENSE) (MPL-2.0).

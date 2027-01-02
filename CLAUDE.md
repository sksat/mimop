# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

mimop is a browser-based multi-architecture microcontroller emulator written in Rust, compiled to WebAssembly. Supports RP2040 (Raspberry Pi Pico, Seeeduino XIAO RP2040) and AVR/ATmega328P (Arduino UNO). The design document ([DESIGN.md](DESIGN.md), written in Japanese) is the primary source of truth for architecture and specifications.

## Development Principles

- **TDD-first, specification-driven**: Test infrastructure and specifications are built BEFORE implementation. Tests define the expected behavior; implementation follows. This is fundamental — never implement features without tests that define correctness.
- **Correctness over performance**: Prioritize determinism and instruction-level correctness. Cycle-perfect optimization and JIT are deferred to later phases.
- **Virtual time model**: All timing uses virtual time, not wall-clock. This ensures deterministic execution and enables deterministic replay for debugging and testing.
- **AI Agent workflow**: The project is designed for Coding AI Agents. Small, well-specified test fixtures guide implementation. Break work into small diffs verifiable against existing tests.
- **Phased implementation**: Implementation phases are organized by dependency, not serial order. See DESIGN.md §14 for the dependency graph and which phases can be worked on in parallel.
- **Design review with smart-friend**: When planning architecture or test design, use the smart-friend skill to get an independent review from an external AI before proceeding. Don't make major design decisions in isolation.
- **Use latest library versions**: When adding new dependencies, research and use the latest stable version. Don't default to older versions from training data.

## Architecture

### System Layers

1. **Emulation Core** — SoC emulators (RP2040, ATmega328P) compiled to WebAssembly, interpreter-based initially
2. **Board Profile** — Static board definition (Pico, XIAO RP2040, Arduino UNO, etc.), fixed wiring baked in at build time
3. **Components** — Displays, memories, buttons, joysticks and LEDs wired to pins with `--component`, `mimop.toml` or the browser client (`mimop/src/components/`)
4. **Frontend UI** — Browser client in `web/`: board, components, terminal, scenario editor
5. **Hardware Backend** — probe-rs/DAP integration for real hardware (Phase G)

### Key Abstractions

- **`Board` trait** — Board-level observation API shared by CLI, WASM bridge, and tests. SoC internals are not exposed. See DESIGN.md §10.3.
- **`BusAccessor` trait** — Bus fabric abstraction. Generic over context type (`Ctx`). RP2040: `SimpleBus`/`ArbitratedBus`. AVR: `Atmega328pBus`. Enables mock bus injection in tests.
- **Global Scheduler** — Virtual-time event queue. `SubsystemKey(u8)` newtype for deterministic tie-breaking. Each subsystem owns its `next_due_time`.
- **Local Scheduler** — Per-subsystem internal scheduling (e.g., PIO block's 4 state machines).
- **JS-WASM boundary** — Minimize crossings: ring buffers (WASM→JS), command queues (JS→WASM). Keep execution loops inside WASM.

### Execution Stages

- Stage 1 (current target): Single-threaded, single-core
- Stage 2: Single-threaded, dual-core
- Stage 3: Multi-worker, dual-core with shared memory

## Test Strategy

Tests are layered, with fixture formats chosen per layer:

| Layer | Fixture Format |
|---|---|
| CPU instruction tests | External data files (declarative, AI-agent-friendly for mass generation) |
| Peripheral contract tests | Rust macros (proptest integration, type-safe, CPU-independent) |
| PIO unit tests | Rust macros |
| Firmware integration tests | Small ELF + expected trace data files |
| HIL tests | Real Pico comparison |

All layers share a common virtual-time-stamped event sequence format. Property-based testing (proptest) targets pure logic and small state machines — CPU instruction semantics, event queues, FIFOs, PIO. Counterexamples are minimized and promoted to permanent fixtures.

Deterministic replay: all external inputs are recorded with virtual timestamps and can be replayed to verify determinism.

## User Documentation

`README.md` tells a new reader what mimop is and how to use it: quick start, boards, the MCU feature matrix, running real-world applications (OS and framework matrix), speed, browser version, CLI usage, scenarios, waveforms, GDB and probe-rs, errata. Keep each section to what a first use needs. `README.ja.md` is its Japanese version: change both together (`scripts/tests/test_readme.py` compares commands and tables). Details go where the reader looks for them: `docs/browser.md` (the screen, `mimop serve`, `--web`), `docs/debugging.md`, `docs/testing.md`, `docs/connecting.md`, `docs/projects.md` (`mimop.toml`), `docs/running-applications.md`, `docs/boards.md` and `docs/boards/` (pinouts, LEDs, buttons, ports; one page for each board and one for each series; pictures from `web/scripts/board-images.mjs`), `docs/mcu.md` and `docs/mcu/` (supported features and limits; one page for each MCU and one for each series) and `docs/agents.md` (for AI agents that use mimop; keep its commands and exit statuses correct). `docs/site` turns the README and these files into mimop.dev/docs/, as HTML, as Markdown and as `llms.txt`; a new document needs a line in `astro.config.mjs` and in `llms.txt.ts`. Test evidence and design rationale go to DESIGN.md, not to user documents. `web/README.md` is for people who change the frontend. When support for a peripheral or a part of a board changes, edit `support.toml` in its SoC or board crate and run `python3 scripts/support.py`. It writes the support tables of both READMEs, `docs/mcu/` and `docs/boards/`. Do not edit those tables by hand. Link every datasheet or manual that a page mentions.

## CLI Tool (mimop)

The `mimop-cli` crate in `cli/` builds the `mimop` binary. Use `mimop/` for board-independent code and Rust scenarios and `scenario-ts/` for TypeScript.

Use `mimop` CLI for firmware execution, debugging, and test automation. Prefer this over writing one-off test code when working with real firmware.

```bash
# Run firmware and see UART output
cargo run -p mimop-cli -- run firmware.elf --verbose --timeout 40us

# Step-by-step trace
cargo run -p mimop-cli -- run firmware.elf --trace --steps 100

# CI assertion check (Phase S-3 Layer 2 assert DSL; see DESIGN.md §13.7)
cargo run -p mimop-cli -- check firmware.elf --timeout 40us \
    --assert 'r0 == 42' --expect-no-halt

# Or drive a list of assertions from a TOML fixture file:
cargo run -p mimop-cli -- check firmware.elf --fixture path/to/fixture.toml
```

Supports ELF, raw binary (`--load-addr`), and UF2 input formats. Use `--board` to select the target board:

```bash
# RP2040 (default)
cargo run -p mimop-cli -- run firmware.elf --board pico

# Run the RP2040 B2 ROM and flash boot path
cargo run -p mimop-cli -- run firmware.elf --board pico --boot rom-flash --bootrom path/to/bootrom-b2.bin

# Run the RP2350 A4 ROM and flash boot path on Pico 2 or XIAO RP2350
cargo run -p mimop-cli -- run firmware.elf --board pico2 --boot rom-flash --bootrom path/to/rp2350-bootrom-a4.bin

# Reproduce a silicon variant and override one erratum
cargo run -p mimop-cli -- run firmware.elf --board pico2 --revision A2 --package qfn80 --errata RP2350-E2=off

# AVR / Arduino UNO
cargo run -p mimop-cli -- run firmware.elf --board arduino-uno

# STM32F411RE / Nucleo-F411RE
cargo run -p mimop-cli -- run firmware.elf --board nucleo-f411re
```

## Code Quality Checks

**Mandatory before code review and commit**: Always run `cargo fmt` and `cargo clippy` after writing code, before requesting review or creating a commit.

```bash
# Format all code
cargo fmt

# Check for lint warnings (fix what you can, document what you defer)
cargo clippy

# Rustdoc must be warning-free (CI denies warnings)
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps
```

- `cargo fmt`: Must produce zero diff. Run it and include formatting changes in your commit.
- `cargo clippy`: Fix all actionable warnings. Warnings that require larger refactoring (e.g., `too_many_arguments`) may be deferred with a note, but new code should not introduce new warnings.
- Run `cargo test` after clippy fixes to ensure nothing breaks.

## Code Review Workflow

**Every commit should pass code-review clean.** Run `cargo fmt`, `cargo clippy`, and `cargo test` first, then use the code-review skill to get an external AI review. If the review raises actionable findings, fix them and re-run the review. Repeat until the review comes back clean. For large changes where full cleanup is impractical, unresolved findings should be acknowledged explicitly.

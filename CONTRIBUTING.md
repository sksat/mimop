# Contributing to mimop

Thanks for your interest in mimop! Bug reports, firmware that misbehaves in
the emulator, and pull requests are all welcome.

Before starting on a larger change (a new peripheral, a new SoC, an
architectural change), please open an issue first so the design can be
discussed. [DESIGN.md](DESIGN.md) (in Japanese) is the primary source of truth
for the architecture and lists the remaining work per phase in §14.

## Development principles

- **Tests first.** mimop is developed test-first and specification-driven:
  write the test (or fixture) that defines the expected behaviour, see it
  fail, then implement. Pull requests that add behaviour without tests will
  be asked to add them.
- **Correctness over performance.** Instruction-level correctness and
  determinism come first. Behaviour should follow the datasheet or the
  architecture reference manual; cite the section in a comment when the
  behaviour is non-obvious, and say so explicitly when something is inferred
  rather than documented.
- **Virtual time only.** Never use wall-clock time inside the emulator. All
  timing goes through the virtual-time scheduler so runs stay deterministic.
- **Small diffs.** Prefer a series of small, independently verifiable commits
  over one large one.

## Where things are

| Directory | Crates |
|---|---|
| `core/` | Scheduler, bus and board interfaces that all chips share |
| `soc/` | One emulator per chip, plus what the RP and STM32 families share |
| `board/` | One crate per board: wiring, LEDs, buttons |
| `peripheral-ip/` | Peripherals used by several chips, and SPI/I2C devices |
| `circuit/`, `wave/`, `coverage/`, `scenario/` | Connections between pins, waveforms, coverage and profiles, TypeScript scenarios |
| `cli/` | The `mimop` command, and a library that re-exports the other crates |
| `web/` | The browser version; `web/bindings/` is its WebAssembly crate |
| `testkit/`, `perf/` | Test helpers, performance measurements |

Third-party sources are git submodules in `third_party/`. Initialise only what you
need, without `--recursive`. The RP2040 and RP2350 firmware tests need
`git submodule update --init third_party/pico-sdk third_party/pico-examples`.

## Test layers

| Layer | Where | Format |
|---|---|---|
| CPU instruction tests | `soc/*/tests/fixtures/` | TOML fixtures |
| Executable instruction specs | `soc/*/src/isa_spec/` | Rust (`InstructionSpec`), checked with proptest |
| Peripheral contract tests | `soc/*/src/**`, `peripheral-ip/` | Rust unit tests / macros |
| Firmware integration tests | `soc/*/tests/`, `board/*/tests/` | small assembly / C / Rust firmware built at test time |
| Operating systems | [`cli/tests/`](cli/tests/README.md) | pinned Zephyr, F Prime, Tock and Hubris sources |
| Web UI | `web/src/**/*.test.ts(x)`, `web/e2e/` | vitest, Playwright |

## Required checks

CI runs the following; please run them locally before opening a pull request:

Some tests use third-party sources pinned as git submodules (FreeRTOS-Kernel,
riscv-tests, pico-sdk and pico-examples). Fetch them once after cloning; without them those tests skip:

```sh
git submodule update --init third_party/freertos-kernel
git submodule update --init third_party/pico-sdk third_party/pico-examples
git submodule update --init --recursive cpu/hazard3/tests/riscv-tests
```

The `icount-gate` job keeps only the Callgrind Ir comparison non-blocking.
Its Valgrind installation, build, `build-firmware`, and fast-path guards
are blocking; `continue-on-error` applies only to the gate step.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_arguments
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps
cargo nextest run --workspace                    # cargo install cargo-nextest
cargo test --workspace --doc                     # nextest does not run doctests
cargo deny check                                 # cargo install cargo-deny
python3 -m unittest discover -s scripts/tests    # release tooling
python3 scripts/release.py lint                  # crates.io metadata
python3 scripts/release.py check-package         # packaged file allow-list
```

For the web UI (Node.js >= 24 and pnpm 10):

```sh
./web/bindings/build-wasm.sh    # needs wasm-pack
cd web
pnpm install --frozen-lockfile
pnpm lint
pnpm test
pnpm test:e2e                   # Playwright; run `pnpm exec playwright install chromium` once
```

### Toolchains for firmware tests

Many integration tests build small firmware images at test time. When a
toolchain is missing, the tests that need it **skip** (they print a message
and pass) rather than fail, so a plain `cargo test` works everywhere. CI sets
`MIMOP_REQUIRE_FIRMWARE=1` so missing toolchains fail the suite. A
change that touches those areas should be tested with the toolchains
installed:

- `arm-none-eabi-gcc` / binutils: RP2040 and RP2350 assembly and C firmware
  (Debian/Ubuntu: `gcc-arm-none-eabi binutils-arm-none-eabi`)
- `clang` with the AVR target and `binutils-avr`: ATmega328P assembly firmware
- `rustup target add thumbv6m-none-eabi`: RTT / defmt Rust firmware
- [`uv`](https://docs.astral.sh/uv/): drives PlatformIO for the Arduino
  sketch tests (`uv sync --project soc/atmega328p/tests/firmware-pio`)
- `gdb-multiarch` / `lldb`: GDB remote protocol tests
- `probe-rs` (`probe-rs-tools` 0.31.0): BMP remote server tests

Some exhaustive or slow tests are `#[ignore]`d and run explicitly, e.g. the
RP2350 Thumb-32 decoder sweep:

```sh
cargo test --release -p mimop-rp2350 --test decoder_match_full -- --ignored
```

If you change instruction decoding, please run it. If you touch the step
loop, also check that the release-mode `perf_regression` tests of
`mimop-rp2040` and `mimop-rp2350` stay above their floors. CI enforces
their ratios in release, but not the absolute steps/s floors.

## Commits and pull requests

- Keep commits focused; describe *why* in the commit message.
- Update DESIGN.md when you change documented behaviour, limitations or the
  remaining-work lists.
- Update `CHANGELOG.md` under `## [Unreleased]` for user-visible changes.
- GitHub Actions in `.github/workflows/` must pin every `uses:` to a full
  `vX.Y.Z` version or a commit SHA, never a major-only tag such as `@v6`.

An independent review by another AI model (the maintainer uses the OpenAI
Codex CLI) is part of the maintainer's own workflow; it is optional for
outside contributors.

## License

By contributing, you agree that your contributions are licensed under the
[Mozilla Public License 2.0](LICENSE), the license of this project. Do not
add third-party code unless its license is compatible; if you do, record it in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Performance gate (instruction counts)

The `icount-gate` CI job measures Callgrind `Ir` in one warmed-up firmware
run per workload, divided by the actual emulated ticks or AVR cycles elapsed.
It compares against `perf/icount-baseline.toml` with a 0.5% default tolerance
(`meta.tolerance_pct`). Dense AVR timer IRQ workloads override this to 2%:
roughly 1.65% of their Ir is in glibc `memcpy`, whose IFUNC selection depends
on the host CPU. Repeated runs on one host give byte-identical counts.
Ir regressions currently warn while the hosted baseline is calibrated;
improvements are reported so the lower baseline can be locked in. The
Valgrind installation, crate build, firmware build, and path guards remain
blocking. The previous `perf_event` counts in DESIGN.md are a different metric.

Path guards also require the expected emulator fast path: single-core RP
`run_until` workloads use fused quiet ticks, including RP2040 and RP2350
`pwm_fade` between PWM output and wrap IRQ deadlines.
RP2040 and RP2350 `pio_uart_tx` and `pio_ws2812` must fast-forward their PIO
polling loops, RP2040
`timer_busy_wait` and `timer_busy_wait64` must fast-forward their TIMER
busy-wait loops, RP2350 `freertos` uses CPU-only batches, STM32F411's flash
`busy_loop` uses multi-instruction batches and its `freertos` idle task
fast-forwards WFI sleep, RP2040 and RP2350
dual-core workloads use the fused dual-core loop, AVR blink and
`millis_compute` use the CPU window, `adc_compute` executes its I/O polling
inside that window, and `step_one` must leave batch
counters at zero. AVR uses elapsed cycles as the denominator because its
instructions take different numbers of cycles; the window counter itself
counts instructions. The dense AVR Timer0/Timer1 fixtures intentionally
measure interrupt delivery through the one-step fallback. `millis_compute`
uses sparse Arduino-style timer interrupts alongside SRAM compute. PlatformIO
sketches are omitted so the gate needs only apt toolchains. The native debug
test `perf/icount/tests/workloads.rs` runs with the workspace tests and
takes about a second on a fast machine.

While the baseline is being calibrated on hosted runners, `Ir` regressions
only warn (`continue-on-error` on the gate step). Path-guard failures, and a
gate that stops before printing its report, fail the job.

On Linux with Valgrind, ARM embedded GCC/binutils, and AVR-capable clang and
binutils, and with the FreeRTOS-Kernel submodule initialised
(`git submodule update --init third_party/freertos-kernel`; the
`rp2350/freertos` workload builds it), run:

```sh
cargo build --locked --profile profiling -p mimop-icount
target/profiling/mimop-icount build-firmware --out target/icount-fw
target/profiling/mimop-icount gate --fw-dir target/icount-fw --baseline perf/icount-baseline.toml --out-dir target/icount-out
```

Exact baseline parity requires the CI Valgrind, glibc, Rust compiler, and
firmware toolchains. Each workload records a fingerprint of loaded firmware
bytes; a mismatch means the firmware must be built with the CI toolchains too.
Use ubuntu:24.04 with the worktree mounted:

```sh
cargo build --locked --profile profiling -p mimop-icount
podman run --rm -v "$PWD:$PWD" -w "$PWD" ubuntu:24.04 bash -c '
  apt-get update -qq &&
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq valgrind binutils-arm-none-eabi gcc-arm-none-eabi binutils-avr clang >/dev/null &&
  target/profiling/mimop-icount build-firmware --out target/icount-fw &&
  target/profiling/mimop-icount gate --fw-dir target/icount-fw --baseline perf/icount-baseline.toml --out-dir target/icount-out'
```

The host-built binary works in this container when it needs glibc <= 2.39.
When the gate fails, download the
`icount-report` artifact, inspect each `.log` and `.callgrind` file with
`callgrind_annotate --inclusive=yes <file>`, and compare the same workload on
the base branch using the same environment.

To update, prefer the `icount-baseline.toml` in the CI run's `icount-report`
artifact, review the changes, and copy it to `perf/icount-baseline.toml`.
Alternatively run the gate with `--update` in the pinned environment. Explain
intended instruction-count increases in the commit message. Update baselines
for improvements too, so later regressions cannot consume the gain.
Use `--only SUBSTR` to measure and compare matching workloads. With
`--update --only SUBSTR`, measured entries merge into the existing baseline;
other entries and tolerance overrides stay intact only when Valgrind, Rust,
glibc, CPU model, and firmware toolchains match the existing baseline. An
existing baseline without recorded glibc or CPU cannot be partially updated.
If any field differs or is unknown, use a full `--update` without `--only`.

### Toolchain or runner-image bumps

Bumping `rust-toolchain.toml` changes the full `rustc -V` embedded by `build.rs`;
the gate treats this as an environment error. Bumping the `ubuntu-24.04` image
can change Valgrind, glibc, and ARM/AVR toolchains and firmware fingerprints.
Both changes make the gate fail by design. In the same PR, take
`perf/icount-baseline.toml` from that PR's `icount-report` artifact (or run a
full `--update` in the pinned container), review it, and commit it.

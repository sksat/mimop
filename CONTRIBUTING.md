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
| `mimop/` | The Rust library: scheduler, bus and board interfaces, components, recordings, Rust scenarios, project files |
| `cli/` | The `mimop` command, the list of boards, the bridge to the browser client |
| `scenario-ts/` | TypeScript scenarios |
| `coverage/`, `debug/` | Coverage and profiles, the GDB server and the emulated debug probe |
| `cpu/` | Arm Cortex-M and RISC-V cores |
| `soc/` | One emulator per chip, plus what the RP and STM32 families share |
| `board/` | One crate per board: wiring, LEDs, buttons |
| `web/` | The browser client; `web/bindings/` is its WebAssembly crate |
| `testkit/`, `perf/` | Test helpers, performance measurements |

Third-party sources are git submodules in `third_party/`. Initialise only what you
need, without `--recursive`. The RP2040 and RP2350 firmware tests need
`git submodule update --init third_party/pico-sdk third_party/pico-examples`.

## Test layers

| Layer | Where | Format |
|---|---|---|
| CPU instruction tests | `soc/*/tests/fixtures/` | TOML fixtures |
| Executable instruction specs | `cpu/cortex-m/tests/isa_m0plus/isa_spec/`, `cpu/cortex-m/tests/isa_m33/isa_spec/`, `soc/atmega328p/tests/isa_avr/isa_spec/` | Rust (`InstructionSpec`), checked with proptest |
| Peripheral contract tests | `soc/*/src/**`, `mimop/src/components/` | Rust unit tests / macros |
| Firmware integration tests | `soc/*/tests/`, `board/*/tests/` | small assembly / C / Rust firmware built at test time |
| Operating systems | [`cli/tests/`](cli/tests/README.md) | pinned Zephyr, F Prime, Tock and Hubris sources |
| Web UI | `web/src/**/*.test.ts(x)`, `web/e2e/` | vitest, Playwright |

## Required checks

CI runs the checks below; please run them locally before opening a pull request.

Some tests use third-party sources pinned as git submodules (FreeRTOS-Kernel,
riscv-tests, pico-sdk and pico-examples). Fetch them once after cloning; without them,
those tests skip:

```sh
git submodule update --init third_party/freertos-kernel
git submodule update --init third_party/pico-sdk third_party/pico-examples
git submodule update --init --recursive cpu/riscv/tests/riscv-tests
```

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_arguments
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps
cargo test --workspace
cargo deny --all-features check                       # cargo install cargo-deny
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
cargo test --release -p mimop-cortex-m --test isa_m33 -- --ignored
```

If you change instruction decoding, please run it. If you touch the step
loop, also check that the release-mode `perf_regression` tests of
`mimop-rp2040` and `mimop-rp2350` stay above their floors. CI enforces
their ratios in release, but not the absolute steps/s floors. CI also compares the
number of executed instructions; [perf/README.md](perf/README.md) describes that gate.

## Commits and pull requests

- Keep commits focused; describe *why* in the commit message.
- Update DESIGN.md when you change documented behaviour, limitations or the
  remaining-work lists.
- Describe user-visible changes at the top of `CHANGELOG.md`, as differences from the last release.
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

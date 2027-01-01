# Performance gate (instruction counts)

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

The RP2350 Hazard3 fixtures use Clang and LLD. `h3_compute` checks batching,
`h3_poll` checks TIMER0 fast-forwarding, and `h3_wfi` checks repeated MTIME wakes.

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
test `perf/icount/tests/workloads.rs` runs with `cargo test --workspace` and
takes about a second on a fast machine.

While the baseline is being calibrated on hosted runners, `Ir` regressions
only warn (`continue-on-error` on the gate step). Path-guard failures, a
workload more than 15% above its baseline, and a gate that stops before
printing its report fail the job (`perf/check-gate-log.sh`). The 15% limit
also applies when the firmware fingerprint or the host differs.

The `game-speed` job measures the web sample `dma-cpu-gamepico` in the same
way, against `perf/icount-game.toml`. The game holds both processors in reset
and runs on the DMA alone. A failure stops the deployment of mimop.dev. To
measure it locally, build the sample (`node scripts/build-samples.mjs
dma-cpu-gamepico` in `web/`), copy it to `DIR/rp2040/dma_cpu_game.elf` and
run the gate with `--fw-dir DIR --only rp2040/dma_cpu_game/run_until
--baseline perf/icount-game.toml`.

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
Use ubuntu:26.04 with the worktree mounted:

```sh
cargo build --locked --profile profiling -p mimop-icount
podman run --rm -v "$PWD:$PWD" -w "$PWD" ubuntu:26.04 bash -c '
  apt-get update -qq &&
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq valgrind binutils-arm-none-eabi gcc-arm-none-eabi binutils-avr clang >/dev/null &&
  target/profiling/mimop-icount build-firmware --out target/icount-fw &&
  target/profiling/mimop-icount gate --fw-dir target/icount-fw --baseline perf/icount-baseline.toml --out-dir target/icount-out'
```

The host-built binary works in this container when it needs glibc <= 2.43.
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

## Toolchain or runner-image bumps

Bumping `rust-toolchain.toml` changes the full `rustc -V` embedded by `build.rs`;
the gate treats this as an environment error. Bumping the Ubuntu runner image
can change Valgrind, glibc, and ARM/AVR toolchains and firmware fingerprints.
Both changes make the gate fail by design. In the same PR, take
`perf/icount-baseline.toml` from that PR's `icount-report` artifact (or run a
full `--update` in the pinned container), review it, and commit it.

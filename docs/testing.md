# Test firmware

Pick the method by what the test has to do:

| You want to | Use |
|---|---|
| check output or registers at the end of a run | [`mimop check`](#check-a-run) |
| run `#[test]` functions on the target | [`cargo test`](#cargo-test) |
| press buttons or send bytes at fixed times | [timed input](#timed-input) |
| react to what the firmware does | [scenarios](#scenarios) |
| see how firmware copes with errors | [faults](#faults) |

All of them give the same result on every run.

## Test from Rust

Add `mimop = { version = "0.1", default-features = false }` to
`[dev-dependencies]`. In a test returning `Result<(), Box<dyn std::error::Error>>`,
create an `Emulator` by board name and pass firmware bytes to `load_firmware`.
Use `run_for(Duration)` to advance virtual time or `run_until(Tick)` for an
absolute tick. Use `run` to wait for UART output or a pin edge before driving
an input. The Rust scenario API needs no async runtime. Use `Emulator::from_project`
to load a local `mimop.toml`, its firmware and wiring. This helper supports
direct boot with strict MMIO. It rejects explicit load addresses, silicon
revisions and errata overrides. Use `mimop::project::load` to inspect all
options and resolved asset paths.

The [library example](../examples/library/src/main.rs) checks a Pico LED
after pressing a switch on GP2. Run it from the repository with Arm GCC installed.

```sh
cd examples/library
./build.sh
cargo run --locked
```

## Check a run

```sh
mimop check fw.elf --timeout 1.6s --expect-uart-contains ready
mimop check fw.elf --timeout 1.6s --assert 'r0 == 42' --expect-no-halt
mimop check fw.elf --fixture path/to/fixture.toml
```

`check` exits with 0 if everything holds, 1 if something does not, and 2 for
invalid input.

## cargo test

mimop can be the runner for on-target tests that use semihosting, on the RP2040
and RP2350 boards. Put this in `.cargo/config.toml` and run `cargo test`:

```toml
[build]
target = "thumbv6m-none-eabi"        # RP2350: thumbv8m.main-none-eabihf

[target.thumbv6m-none-eabi]
runner = "mimop test-runner --board pico"   # RP2350: --board pico2
rustflags = ["-C", "link-arg=-Tlink.x"]
```

[semihosting-hello](../examples/semihosting-hello/) and
[defmt-test-hello](../examples/defmt-test-hello/) are complete projects.
`embedded-test` does not work yet.

| Exit status | Meaning |
|---|---|
| 0 | Success |
| 1–255 | The status that the firmware passed |
| 101 | The firmware halted, for example in `panic-probe` |
| 124 | Time limit (10 virtual seconds; change it with `--timeout 15s`) |
| 2 | Wrong options, or the file could not be loaded |

Firmware can also exit with 2, 101 or 124. A line that starts with `error:`,
`HALTED:` or `TIMEOUT:` on stderr tells you it was mimop.

Semihosting has no file access, and stdin is empty.

## Timed input

```toml
# events.toml
version = 1

[[event]]
t = "1ms"
gpio = "GP2"
level = "high"
```

```sh
mimop run fw.elf --input events.toml --timeout 100ms
mimop run fw.elf --timeout 100ms --stimulus capture.vcd --stimulus-map D0=GP2 --stimulus-map D1=uart0@115200
```

`--stimulus` plays back a waveform, for example from a logic analyser.
`--record-input rec.toml` stores what a run received, as a file for `--input`.

An event at `t = "2ms"` follows clock changes. Use `tick = 100` for an exact clock position.

## Faults

Faults are events in the same file. `mimop faults --board pico` lists what a
board accepts.

```toml
[[event]]
t = "2ms"
fault = "sram-xor"        # flip bits in RAM; flash-xor does it in flash
addr = 0x20000100
xor = 0x04

[[event]]
t = "3ms"
fault = "reg-xor"         # flip bits in a CPU register
reg = "sp"
xor = 0x10

[[event]]
t = "4ms"
fault = "uart-rx-error"   # framing, parity, break or noise
uart = 0
error = "framing"
bytes = [0x41]

[[event]]
t = "5ms"
fault = "dma-bus-error"   # RP2040 and RP2350, while the channel is busy
channel = 0
access = "read"

[[event]]
t = "6ms"
fault = "watchdog-reset"
```

## Scenarios

Scenarios are written in TypeScript. They wait for UART output or a pin change, give
the next input and check the results:

```ts
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
}
```

```sh
mimop run fw.elf --scenario press.ts --vcd out.vcd
mimop scenario-types > mimop-scenario.d.ts    # types for your editor
```

[examples/scenarios](../examples/scenarios/) has more, with a `tsconfig.json` for
the types. The browser version runs the same scenarios.

- A scenario passes when it returns, and any tasks it started have finished too.
  It fails after ten virtual seconds; `--timeout` changes that.
- Durations use the clock at reset, also after the firmware has changed it. On a
  Nucleo-H743 that goes from 64 to 400 MHz, `"1s"` lasts 0.16 s.
- Every instruction is stepped singly, so a scenario runs much slower than a
  plain run: about 5 million ticks per second.
- Random numbers come from `--seed`, so they repeat.
- Patterns for UART lines use Rust's regular expressions, without lookaround.

[DESIGN.md §11.7](../DESIGN.md#117-シナリオ-typescript) (Japanese) defines the
exact order of events.

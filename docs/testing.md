# Test firmware

Pick the method by what the test has to do:

| You want to | Use |
|---|---|
| check output or registers at the end of a run | [`mimop check`](#check-a-run) |
| run `#[test]` functions on the target | [`cargo test`](#cargo-test) |
| test firmware from a Rust program | [the `mimop` crate](#test-from-rust) |
| press buttons or send bytes at fixed times | [timed input](#timed-input) |
| react to what the firmware does | [scenarios](#scenarios) |
| see how firmware copes with errors | [faults](#faults) |

All of them give the same result on every run.

## Check a run

```sh
mimop check fw.elf --timeout 1.6s --expect-uart-contains ready
mimop check fw.elf --timeout 1.6s --assert 'r0 == 42' --expect-no-halt
mimop check fw.elf --timeout 200000tick --fixture checks.toml
```

An `--assert` expression is evaluated at the end of the run and must be true:

| In the expression | |
|---|---|
| `r0`, `sp`, `lr`, `pc` and the other registers | CPU registers of core 0 |
| `memory_u8[0x20000000]`, `memory_u16`, `memory_u32`, `memory_u64` | Memory at an address |
| `gpio_out`, `gpio_oe` | Output level and output enable, one bit per pin of the MCU |
| `halted`, `tick` | Whether the CPU has halted, and the clock cycles since reset |
| `==` `<` `&&` `\|\|` `!` `+` `&` `<<` … | The operators of Rust, with its precedence |

`--fixture` reads the same expressions from a file. The firmware, the board and the length of the
run still come from the command line; `firmware` is required in the file but not used:

```toml
firmware = "fw.elf"

[[assertion]]
name = "the interrupt ran once"
expr = "memory_u32[0x20010000] == 1"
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

## Test from Rust

The `mimop` crate runs an emulated board inside a Rust test. Add it to `Cargo.toml`:

```toml
[dev-dependencies]
mimop = "0.1"
mimop-pico = "0.1"
```

```rust
use mimop::{Emulator, scenario::uart};
use std::time::Duration;

#[test]
fn button_lights_the_led() -> Result<(), Box<dyn std::error::Error>> {
    let mut emu = Emulator::new(mimop_pico::Pico::new)?;
    emu.load_firmware(&std::fs::read("fw.elf")?)?;
    emu.run(|s| async move {
        s.wait(uart(0).line("ready")).within(Duration::from_millis(10)).await?;
        s.gpio(2)?.set(true)?;
        s.wait(uart(0).line("pressed")).within(Duration::from_millis(10)).await?;
        Ok(())
    })?;
    assert_eq!(emu.led_on(), Some(true));
    Ok(())
}
```

| Method | |
|---|---|
| `Emulator::new(mimop_pico::Pico::new)` | Creates a Pico and keeps the constructor for reloads and state restoration |
| `Emulator::from_project(path, &registry)` | Loads a [project](projects.md) with its firmware and components |
| `run` | Runs an async block that waits for UART output or pin changes and drives inputs. No async runtime is needed |
| `run_for` | Runs for a `Duration` of virtual time |
| `run_until` | Runs to an absolute clock tick |

Create a registry with `mimop::BoardRegistry::new()` and call `registry.register("pico", mimop_pico::Pico::new)` for each board you need. Use `mimop_cli::board_registry()` for all built-in boards. An unknown board ID returns `BuildError::UnknownBoard` inside `ProjectError::Build`.

`from_project` accepts projects that set neither `boot`, `mmio`, `load_addr`, `revision` nor
`errata`. For the others, `mimop::project::load` returns the settings and the paths of the files.

[examples/library](../examples/library/) is a complete program. It needs the Arm GNU
toolchain:

```sh
cd examples/library
./build.sh
cargo run --locked
```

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

A [scenario](#scenarios) has the same faults as functions, so it can wait for the right
moment and then check that the firmware recovers:

```ts
s.fault.sramXor(0x20000100, 0x04);
s.fault.regXor(0, "sp", 0x10);           // core 0
s.fault.uartRxError(0, "A", "framing");
s.fault.dmaBusError(0, "read");
s.fault.watchdogReset();
```

- [fault_watchdog.ts](../examples/scenarios/fault_watchdog.ts) resets a Pico through
  the watchdog, then waits until the firmware works again and has reported the cause.
- [fault_noise.ts](../examples/scenarios/fault_noise.ts) sends broken UART bytes and
  flips bits in RAM, and checks that the firmware still answers a button.

On RP2040 and RP2350 a watchdog reset restarts only what the firmware selected in
`PSM.WDSEL`, as on the chip. `watchdog_enable()` of the Pico SDK selects it. Firmware
that never set it keeps running.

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

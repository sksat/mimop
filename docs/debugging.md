# Inspect and debug

`mimop run --help` lists every option.

## How long a run lasts

A run ends after 100,000 clock cycles unless you pass `--timeout`. On a Pico that is less than
a millisecond.

| `--timeout` | The run ends |
|---|---|
| `500us`, `200ms`, `1.5s` | after this much virtual time, also when the firmware changes its clock |
| `100000tick` | at this clock cycle, counted from reset |

`--gdb` cannot be combined with `--timeout`, because GDB decides when to stop.

## Output and traces

```sh
mimop run fw.elf --verbose --timeout 1.6s   # UART output and a summary
mimop run fw.elf --rtt --timeout 1.6s       # RTT and defmt, up channel 0
mimop run fw.elf --trace --steps 100        # program counter of each step
mimop run fw.elf --trace-regs --steps 100   # all registers
```

RTT works on every board except the Arduino UNO.

## Waveforms

The [README](../README.md#recording-and-viewing-waveforms) shows an example. Pins are sampled between
instructions, and UART lines are drawn from the bytes and the baud rate. PulseView may
guess a very high sample rate; import with `-I vcd:downsample=N` then.

## GDB and LLDB

```sh
mimop run fw.elf --gdb 1234
gdb-multiarch fw.elf -ex 'set can-use-hw-watchpoints 0' -ex 'target remote :1234'
```

There are no hardware watchpoints. The option above makes `watch` use software
watchpoints instead. On RP2040 and RP2350 Arm boards, use `info threads`
and `thread 2` to select core 1. The second core normally waits for firmware to launch it.

When the firmware executes `BKPT`, GDB reports `SIGTRAP` with the PC on that
instruction. To skip it, use `set $pc = $pc + 2` and then `continue`. Continuing
from the same address hits the instruction again.

## probe-rs and humility

Use Glasgow TCP on the RP2040, RP2350 Arm and supported STM32 boards.
Start one server per command. Port zero picks an available localhost port
and prints the matching probe-rs command.

```sh
mimop run current.elf --board pico2 --probe-port 2345
# In another terminal
probe-rs run --probe 20b7:9db1:tcp:127.0.0.1:2345 --chip RP235x next.elf
```

Use `--chip RP2040` on Pico and XIAO RP2040. The built-in flash algorithms
execute on the simulated CPU and call the DirectElf ROM functions. No ROM
image or chip description is needed. With the same selector and chip,
use `download --verify next.elf` to check flash, `attach current.elf` to
read RTT or defmt without downloading, or `reset` to restart.

```sh
mimop run current.elf --board nucleo-f411re --probe-port 2345
probe-rs download --verify --probe 20b7:9db1:tcp:127.0.0.1:2345 --chip STM32F411RETx next.elf
```

Other chip names are `STM32F446RETx`, `STM32F103C8Tx` (Blue Pill),
`STM32G071RBTx`, `STM32L476RGTx`, `STM32H743ZITx` and `STM32H753ZITx`.
A slow debug build can exceed the loader timeout.

With halting debug enabled, a firmware `BKPT` sets `DFSR.BKPT` and stops the
core at the instruction. On the RP2040 and STM32G071, a `BKPT` without halting
debug raises HardFault. The semihosting runner handles `BKPT #0xAB` before execution.

Use `--bmp` for Black Magic Probe clients. The probe-rs BMP driver cannot
select the RP2040 multidrop ports. With `--bmp-keep-alive` the firmware keeps running between clients. Tools that
open a new connection for every command need this, such as humility, the debugger
of Hubris:

```sh
mimop run final.elf --board nucleo-h743zi2 --bmp 2345 --bmp-keep-alive &
humility -a build-demo-stm32h743-nucleo-image-default.zip -p 1d50:6018:127.0.0.1:2345 tasks
```

humility cannot attach to any Black Magic Probe without a
[small patch](../cli/tests/README.md#humility).

## Coverage and profiles

Both need an ELF; coverage also needs its debug information.

```sh
mimop run fw.elf --coverage coverage.info --profile-folded stacks.folded \
    --profile-top 10 --timeout 1.6s
genhtml coverage.info --output-directory coverage-html
inferno-flamegraph stacks.folded > flamegraph.svg
```

The profile counts virtual ticks. `--profile` is something else: it prints the
emulator's own counters.

## Save and restore

```sh
mimop run fw.elf --timeout 1.6ms --save-state boot.state
mimop run --load-state boot.state --timeout 1.6ms
```

A state holds the whole board, including flash, RAM and components.

- `--save-state` saves at the end of the run. To stop and save earlier, add
  `--save-state-at 1ms`.
- After `--load-state`, durations count from the restored state: `--timeout 2s` runs for
  two more seconds. Ticks still count from the original reset.
- Neither option works together with `--input`, `--record-input`, `--scenario`, `--rtt`, `--vcd`,
  GDB, BMP or semihosting. A restored run takes no firmware file, since the state contains it.
- States from another version of mimop may be rejected.

## When a run halts

| Message | What to do |
|---|---|
| An access to a peripheral that is not emulated | Try `--mmio lenient`. The registers of such peripherals then store what is written, starting at their reset value. They never change by themselves, so firmware that waits for a ready bit still hangs. |
| A CPU fault | By default it goes to the firmware's fault handler, and only a lockup halts. `--fault-policy halt` stops at the fault itself (RP2040 and RP2350). |
| `unsupported: ...` | The firmware uses a mode that mimop does not emulate. See [MCU support](mcu.md). |

`--verbose` also lists where the emulation was more tolerant than the chip.

## Boot ROMs

mimop starts an ELF at its vector table. To go through the real boot ROM of an
RP2040 or RP2350, fetch an official image. mimop does not ship it.

```sh
scripts/fetch-rp2040-bootrom.sh --accept-mufplib-licence --revision b2   # read the licence note first
mimop run fw.elf --board pico --boot rom-flash --bootrom ~/.cache/mimop/rp2040-bootrom-b2.bin

scripts/fetch-rp2350-bootrom.sh --revision a4
mimop run fw.elf --board pico2 --boot rom-flash --bootrom ~/.cache/mimop/rp2350-bootrom-a4.bin
```

`MIMOP_RP2040_BOOTROM` and `MIMOP_RP2350_BOOTROM` can replace `--bootrom`.
Booting over USB is not possible.

The image has to match the [chip revision](../README.md#chip-revisions-and-errata):
`--revision`, and for the RP2350 also `--package qfn60` or `qfn80`.

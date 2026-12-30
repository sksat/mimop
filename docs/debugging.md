# Inspect and debug

`mimop run --help` lists every option.

A run ends after 100,000 ticks of the chip's clock (less than a millisecond on a
Pico) unless you pass `--timeout`. Use a duration such as `500us`, `200ms` or
`1.5s` for virtual time. It follows changes to the chip’s clock. Use `100tick`
or `100ticks` for an absolute clock position. Tick positions must be integers.
Execution stops at the first step boundary at or after the limit. GDB controls
execution itself, so `--gdb` and `--timeout` cannot be combined.

## Output and traces

```sh
mimop run fw.elf --verbose --timeout 1.6s   # UART output and a summary
mimop run fw.elf --rtt --timeout 1.6s       # RTT and defmt, up channel 0
mimop run fw.elf --trace --steps 100             # program counter of each step
mimop run fw.elf --trace-regs --steps 100        # all registers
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

There are no hardware watchpoints, so
turn them off as above before you use `watch`.

When the firmware executes `BKPT`, GDB reports `SIGTRAP` with the PC on that
instruction. To skip it, use `set $pc = $pc + 2` and then `continue`. Continuing
from the same address hits the instruction again.

## probe-rs and humility

probe-rs can connect to the RP2040 and STM32 boards. No debug probe is
needed: mimop speaks the network protocol of the Black Magic Probe, which probe-rs
supports.

```sh
mimop run fw.elf --bmp 2345
probe-rs run --probe 1d50:6018:127.0.0.1:2345 --protocol swd \
    --chip-description-path mimop-bmp-chip.yaml --chip mimop-rp2040 fw.elf    # in another terminal
```

The RP2040 needs the chip description
[mimop-bmp-chip.yaml](../examples/rp2040-rtt-hello/mimop-bmp-chip.yaml), because
probe-rs cannot select an RP2040 core through a Black Magic Probe. For STM32,
omit the chip description and select the part on the board. For example,
start the server with the current image and download a replacement from
another terminal.

```sh
mimop run current.elf --board nucleo-f411re --bmp 2345
probe-rs download --verify --protocol swd --probe 1d50:6018:127.0.0.1:2345 --chip STM32F411RETx next.elf
```

Other chip names are `STM32F446RETx`, `STM32F103C8Tx` (Blue Pill),
`STM32G071RBTx`, `STM32L476RGTx`, `STM32H743ZITx` and `STM32H753ZITx`.
A slow debug build can exceed the loader timeout.

With halting debug enabled, a firmware `BKPT` sets `DFSR.BKPT` and stops the
core at the instruction. On the RP2040 and STM32G071, a `BKPT` without halting
debug raises HardFault. The semihosting runner handles `BKPT #0xAB` before execution.

With `--bmp-keep-alive` the firmware keeps running between clients. Tools that
open a new connection for every command need this, such as humility, the debugger
of Hubris:

```sh
mimop run final.elf --board nucleo-h743zi2 --bmp 2345 --bmp-keep-alive &
humility -a build-demo-stm32h743-nucleo-image-default.zip -p 1d50:6018:127.0.0.1:2345 tasks
```

humility cannot attach to any Black Magic Probe without a
[small patch](../mimop/tests/README.md#humility).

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

A state holds the whole board, including flash and RAM. Add `--save-state-at 1ms`
to stop and save at a specific point within the run. Both `--save-state-at` and
`--timeout` count durations from reset on a fresh run or from the restored state
with `--load-state`. For example, `--timeout 2s` gives a restored run two more
virtual seconds. Warm resets and watchdog resets leave the deadline unchanged.
Tick positions remain absolute across restores. The default budget after a
restore is another 100,000 cycles. Loading, input, VCD and debugger options do not work together with
`--load-state`.

## When a run halts

| Message | What to do |
|---|---|
| An access to a peripheral that is not emulated | Try `--mmio lenient`. The registers of such peripherals then store what is written, starting at their reset value. They never change by themselves, so firmware that waits for a ready bit still hangs. |
| A CPU fault | By default it goes to the firmware's fault handler, and only a lockup halts. `--fault-policy halt` stops at the fault itself (RP2040 and RP2350). |
| `unsupported: ...` | The firmware uses a mode that mimop does not emulate. See [MCU support](mcus.md). |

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

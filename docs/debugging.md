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

RTT works on every board except the Arduino UNO and Nano.

## Waveforms

The [README](../README.md#recording-and-viewing-waveforms) shows an example. Pins are sampled between
instructions, and UART lines are drawn from the bytes and the baud rate. PulseView may
guess a very high sample rate; import with `-I vcd:downsample=N` then.

## GDB and LLDB

```sh
mimop run fw.elf --gdb 1234
gdb-multiarch fw.elf -ex 'target remote :1234'
```

Choose one server command and run the client in another terminal. Use the same
ELF for both. The server waits before the first instruction.

| MCU | Server | Client |
|---|---|---|
| nRF52840 | `mimop run fw.elf --board nrf52840-dk --gdb 1234` | `gdb-multiarch fw.elf -ex 'target remote :1234'` |
| nRF52840 Dongle | `mimop run fw.elf --board nrf52840-dongle --gdb 1234` | `gdb-multiarch fw.elf -ex 'target remote :1234'` |
| RP2350 Hazard3 | `mimop run rv.elf --board pico2 --gdb 1234` | `gdb-multiarch rv.elf -ex 'target remote :1234'` |
| CH32X035 | `mimop run rv.elf --board xiao-ch32x035 --gdb 1234` | `riscv64-unknown-elf-gdb rv.elf -ex 'target remote :1234'` |
| ATmega328P | `mimop run fw.elf --board arduino-uno --gdb 1234` | `avr-gdb fw.elf -ex 'target remote :1234'` |

Substitute `arduino-nano` for the Arduino Nano, and `xiao-nrf52840` or `xiao-rp2350` for the corresponding XIAO board.
For LLDB on the Arm boards, use `lldb fw.elf -o 'gdb-remote 127.0.0.1:1234'`.
For RP2040, Arm RP2350 and STM32, use the first example with the desired
[`--board` name](boards.md). The RP2350 selects its architecture from the ELF.
Use `info threads` and `thread 2` to inspect the second core on either RP chip.

Try `break main`, `continue`, `info registers`, `stepi` and `detach`. Use `load`
to write the ELF through the debugger. On AVR, GDB uses byte addresses for
flash and PC. Examine SRAM with `x/8bx 0x800100` and EEPROM with
`x/8bx 0x810000`. Peripheral I/O writes through the AVR data window are limited
to SP and SREG.

Use `watch`, `rwatch` and `awatch` for CPU writes, reads or both. For example,
`watch *(unsigned int *)0x20000100` watches a word in RP SRAM. On Cortex-M,
the server decodes common Thumb loads and stores, including PUSH, POP,
LDM, STM, exclusive and floating-point transfers. It predicts the access
before execution. Faults, failed exclusive stores, interrupts and sleep
can give inaccurate stops. For a change of value
on those instructions, use `set can-use-hw-watchpoints 0` before `watch`.
Hazard3 and QingKe V4C also recognize atomic instructions. An attempted SC
can trigger even if it fails. QingKe V4C recognizes XW. DMA is excluded. Software and hardware
instruction breakpoints use host address
comparisons. A firmware trap stops at its own PC. Advance by two bytes for
AVR BREAK or C.EBREAK and four for EBREAK before continuing.

When the firmware executes `BKPT`, GDB reports `SIGTRAP` with the PC on that
instruction. To skip it, use `set $pc = $pc + 2` and then `continue`. Continuing
from the same address hits the instruction again.

## probe-rs and humility

`--probe-port` opens a network port that probe-rs treats as a Glasgow debug probe. Start
mimop with any firmware for the board, then run probe-rs in another terminal:

```sh
mimop run current.elf --board pico2 --probe-port 2345

# in another terminal
probe-rs run --probe 20b7:9db1:tcp:127.0.0.1:2345 --chip RP235x next.elf
```

With port 0, mimop picks a free port. It prints the matching probe-rs command in either case.

| Board | `--chip` |
|---|---|
| Pico, XIAO RP2040 | `RP2040` |
| Pico 2, XIAO RP2350, Arm ELF | `RP235x` |
| nRF52840 DK, nRF52840 Dongle, XIAO nRF52840 | `nRF52840_xxAA` |
| Nucleo-F411RE, Nucleo-F446RE | `STM32F411RETx`, `STM32F446RETx` |
| Blue Pill | `STM32F103C8Tx` |
| Nucleo-G071RB, Nucleo-L476RG | `STM32G071RBTx`, `STM32L476RGTx` |
| Nucleo-H743ZI2, Nucleo-H753ZI | `STM32H743ZITx`, `STM32H753ZITx` |

| probe-rs command | Effect |
|---|---|
| `run next.elf` | program the flash, run, and print RTT or defmt |
| `download --verify next.elf` | program the flash and read it back |
| `attach current.elf` | print RTT or defmt without programming |
| `reset` | restart the firmware |

For example, start `mimop run current.elf --board xiao-nrf52840 --probe-port 2345`.
Run one command per server invocation. For RTT and defmt, give probe-rs the
ELF with the matching symbols and leave mimop's own `--rtt` off.

```sh
probe=20b7:9db1:tcp:127.0.0.1:2345
probe-rs download --probe "$probe" --chip nRF52840_xxAA --verify next.elf
probe-rs run --probe "$probe" --chip nRF52840_xxAA next.elf
probe-rs attach --probe "$probe" --chip nRF52840_xxAA current.elf
probe-rs reset --probe "$probe" --chip nRF52840_xxAA
```

The RISC-V cores of the RP2350 and the CH32X035 need probe-rs 0.32. The RP2350 uses
SWD. probe-rs 0.32.0 has no flash algorithm for `RP235x_riscv`, so load the flash with GDB
there. The CH32X035 uses the JTAG adapter that `--bmp` opens; name the chip explicitly
because mimop does not emulate a WCH-Link.

```sh
mimop run rv.elf --board pico2 --probe-port 2345
# In another terminal
probe-rs read --probe 20b7:9db1:tcp:127.0.0.1:2345 --protocol swd --chip RP235x_riscv b32 0x10000000 1

mimop run rv.elf --board xiao-ch32x035 --bmp 2345
# In another terminal
probe-rs download --probe 1d50:6018:127.0.0.1:2345 --protocol jtag --chip CH32X035G8U6 --verify next.elf
```

The flash loader of probe-rs runs on the emulated CPU, so a debug build of mimop can be
too slow for its timeout.

When a debugger is connected, a `BKPT` in the firmware stops the core at that instruction.
Without a debugger, `BKPT` raises HardFault on the RP2040 and STM32G071. Semihosting
handles `BKPT #0xAB` before that.

`--bmp` opens a port that speaks the protocol of the Black Magic Probe instead. humility,
the debugger of Hubris, needs it. humility opens a new connection for every command, so
add `--bmp-keep-alive` to keep the firmware running in between:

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

The boot ROM of the RP2350 starts Arm and RISC-V images. It begins on the Arm cores and restarts
them as RISC-V cores when the flash holds a RISC-V image, as on the chip.

`MIMOP_RP2040_BOOTROM` and `MIMOP_RP2350_BOOTROM` can replace `--bootrom`.

`--boot rom-usb` loads a UF2 file the way a PC does. The chip starts with BOOTSEL
held, the file is copied to the USB drive of the boot ROM, and the ROM programs the
flash and restarts.

```sh
mimop run fw.uf2 --board pico --boot rom-usb --bootrom ~/.cache/mimop/rp2040-bootrom-b2.bin
mimop run fw.uf2 --board pico2 --boot rom-usb --bootrom ~/.cache/mimop/rp2350-bootrom-a4.bin
```

The image has to match the [chip revision](../README.md#chip-revisions-and-errata):
`--revision`, and for the RP2350 also `--package qfn60` or `qfn80`.

### RP2350 debug audit

* GDB exposes two Arm threads and the registers of both security states. The server keeps
  breakpoints and watches in the session. Saving the machine preserves
  firmware and peripherals. Reconnecting requires rearming the debugger.
* Each Arm MEM-AP exposes eight FPB slots and four DWT comparators. Enable
  DEMCR.TRCENA before using the DWT. Data value matching uses readable
  memory after the instruction, so it misses peripheral values. The cycle
  and sleep counters use emulator ticks. EXCCNT approximates transitions
  between exception numbers. See
  [RP2350 §§3.7.4.10–11](https://datasheets.raspberrypi.com/rp2350/rp2350-datasheet.pdf) and
  [Arm DDI0553 B14.2](https://community.arm.com/cfs-file/__key/communityserver-discussions-components-files/471/DDI0553B_5F00_y_5F00_armv8m_5F00_arm.pdf).
  The explicit four-comparator description takes precedence over the
  conflicting DWT_CTRL reset fields in table 149.
* Reset catch is per core. Other DEMCR catch bits have no effect. Core 1
  parks until launch. MEM-AP can access memory while a core sleeps.
  RP-AP rescue holds off MEM-AP until release. Power-up delay, forced
  oscillator inputs and power overrides are missing.
* Hazard3 supports hart selection, group requests, reset holds, SBA and
  GPR transfers. The two-word program buffer supports 32-bit integer
  register operations, loads, stores, fences and CSR access. Other
  operations can report an abstract command exception. The four Debug-mode
  triggers match exact execution addresses. Load, store and instruction
  count triggers are absent on this chip ([RP2350 §3.8.5.4](https://datasheets.raspberrypi.com/rp2350/rp2350-datasheet.pdf)). Guest trigger CSRs,
  M-mode trigger traps and full Debug-mode privilege behavior are missing.
  The probe-rs 0.32 target file assigns no flash algorithm to
  `RP235x_riscv`. Use GDB for loading.
* To record software ITM packets, enable DEMCR.TRCENA, ITM_TCR.ITMENA
  and the desired ITM_TER0 ports. Drain `scs0.take_itm_packets()` or
  `scs1.take_itm_packets()` before the 64 KiB host recording fills.
  Snapshots preserve configuration and omit the host recording.
  Timestamps, synchronization, unprivileged port selection, backpressure
  and stream formatting are unavailable. TRACEBUSID only reads back.
* A debug port without Secure access sees Non-secure memory and registers only, and halts a core
  only in Non-secure state. DSCSR selects the bank that a probe reads. The debug flags and
  debug keys in OTP lock the access ports that a Black Magic Probe client or
  probe-rs uses. The GDB server of `--gdb` ignores them. Trace capture needs
  external TPIU samples. See [MCU coverage](mcu.md) for the trace limits.

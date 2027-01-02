# MCU support

A [board definition](boards.md#define-a-custom-board) names the pins
and describes the wiring. The selected MCU determines which pads are bonded,
which functions they can select and which ADC channels they feed.

The native browser client uses each MCU board’s reported GPIO and UART inputs. See [custom boards](boards.md#define-a-custom-board).
GPIO indices count 16 per STM32 port. The second bank covers PE through PH where present in the model. The board’s input mask determines which pins accept a drive.

This page lists the supported features of each MCU. The
[feature table](../README.md#mcu-features) compares the MCUs at a glance.

[RP2040 and RP2350](#rp2040-and-rp2350) ·
[STM32](#stm32) ·
[ATmega328P](#atmega328p) ·
[CH32X035](#ch32x035) ·
[nRF52840](#nrf52840)

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this MCU

The emulation follows the datasheets and reference manuals. It has not been compared
with real chips yet.

If firmware uses a feature marked ❌, the emulator stops and names the reason, such as
`STM32G071 SLEEPDEEP reserved PWR_CR1.LPMS=2`. The firmware's fault handlers
do not run. Where a feature has no effect instead, the notes say so. With
`--mmio lenient`, peripherals that are not emulated act as plain storage; see
[Inspect and debug](debugging.md#when-a-run-halts).

## Instruction timing

Arm and RISC-V instructions have a base cost of one clock cycle. RP2350 RCP instructions can add up to 127 cycles.
Flash wait states, caches and exception entry add no time. A delay loop tuned on a real
board therefore has a different length. AVR instructions take the cycles given in the
datasheet.

The DWT cycle counter (`CYCCNT`) counts at the CPU clock. On the STM32H743 and H753 the DWT
is locked after power-on, and firmware must write `0xC5ACCE55` to `DWT_LAR`
(`DWT::unlock()` in the `cortex-m` crate) before it can start the counter.

## Sleep modes

On the Arm and RISC-V cores, `WFI` and `WFE` sleep until the next interrupt or event. Deep
sleep modes also stop clocks or power:

| MCU | Modes | Wakes up from | Missing |
|---|---|---|---|
| ATmega328P | [Six modes](#avr-sleep) | see [AVR sleep](#avr-sleep) | · |
| RP2040 | [SLEEP, DORMANT](#deep-sleep-on-the-rp2040-and-rp2350) | Timer, UART, pins, RTC | None |
| RP2350 | [SLEEP, DORMANT, POWMAN P0 and P1](#deep-sleep-on-the-rp2040-and-rp2350) | Timer, UART, pins, AON timer | POWMAN rail voltages, thresholds and sequencing |
| STM32 F103 | Stop, Standby | EXTI pins and RTC. Standby: PA0, RTC alarm | Stop during SPI, I2C or USB transfers |
| STM32 F411 / F446 | Stop, Standby | EXTI pins and RTC. Standby: PA0 (also PC13 on the F446), RTC | Stop during SPI, I2C or USB transfers |
| STM32 G071 | Stop 0 and 1, Standby, Shutdown | EXTI pins, RTC, UART, I2C1 address. Standby: PA0, PC13, PA2, PC5, PB5, RTC | Stop during SPI or I2C transfers, wake-up by UART address, `SLEEPONEXIT` |
| STM32 L476 | Stop 0, 1 and 2, Standby, Shutdown | EXTI pins, RTC, UART, I2C address (only I2C3 in Stop 2). Standby: PA0, PC13, PA2, PC5, RTC | Wake-up by UART address, Stop 2 from low-power Run |
| STM32 H743 / H753 | Stop, Standby | EXTI pins, RTC, UART, I2C address. Standby: `WKUP` pins, RTC | Domains in different power modes |

On the STM32, the firmware goes on after Stop and restarts after Standby or Shutdown.
The oscillators start without a delay. The emulator halts with a message when the firmware
uses one of the missing features.

## Errata

The tables list every erratum of the chip and the revisions it affects. mimop reproduces those of
the [selected revision](../README.md#chip-revisions-and-errata), and `--errata` turns single ones
on or off.

✅ reproduced, 🟡 partly reproduced, ROM: a defect of the boot ROM, which appears when
[the ROM of that revision](debugging.md#boot-roms) runs, ❌ not reproduced yet

### ATmega328P errata

| Erratum | Revisions | | Behaviour |
|---|---|:-:|---|
| OSC32K | A, B | ✅ | The CPU does not start with CKSEL 4 or 5. Asynchronous Timer2 warns once on a connected crystal and keeps the nominal frequency, because Microchip gives no error magnitude. The UNO has no 32 kHz crystal, so it does not start with these settings on any revision. |
| TWI-SETUP | D | ✅ | Warns once if a slave transmitter writes TWDR and clears TWINT in consecutive instructions above 2 MHz. Put a delay between them. Microchip specifies no minimum delay, so mimop checks for adjacent two-cycle stores. It does not inject a false START or STOP. |
| ACME-MUX | A, B, D | ✅ | Setting ACME with MUX3 high disconnects the multiplexer until ACME is cleared. The ADC and the comparator then read 0 mV, as the floating level is not documented, and mimop warns once. Clear MUX3 before setting ACME. |

Their names on the command line start with `ATMEGA328P-`. The source is Microchip DS80000855.

### RP2040 errata

| Erratum | Revisions | | Behaviour |
|---|---|:-:|---|
| E1 | B0, B1, B2 | ✅ | The watchdog counts down twice per tick. |
| E2 | B0, B1 | ✅ | A token for an aborted endpoint latches NAK on all endpoints until the USB controller is reset. |
| E3 | B0, B1, B2 | ✅ | USB host: completion of an interrupt endpoint can report the buffer select of the previous transfer. |
| E4 | B0, B1, B2 | ✅ | USB host: in single-buffered mode the status can be written to the upper half of the buffer control register. |
| E5 | B0, B1 | 🟡 | Traffic on the USB bus keeps the device in reset until the bus is idle for 800 µs. mimop checks the idle time at each token. The workaround of the Pico SDK, which shows an idle bus through GPIO15, works. |
| E6 | B0, B1 | 🟡 | The digital inputs of GPIO26–29 start enabled. With `--boot rom-flash` the ROM sets the pads. |
| E7 | B0, B1, B2 | ✅ | The COUNT registers of ROSC and XOSC are unreliable. The datasheet does not say which wrong value they return, so mimop returns the right one and reports the read. |
| E8 | B0, B1, B2 | ❌ | Aborting an XIP stream and starting the next one at once. mimop fills the stream FIFO without a QSPI read in flight. |
| E9 | B0, B1, B2 | ROM | The ROM cannot boot into the XIP cache used as SRAM. |
| E10 | B0, B1, B2 | ✅ | BADWRITE of ROSC is unreliable. Handled like E7. |
| E11 | B0, B1, B2 | ❌ | Nonlinearity of the ADC. |
| E12 | B0, B1, B2 | ❌ | Wrong READ_ADDR and WRITE_ADDR while the DMA transfers to a wrapping or fixed address. mimop completes a read and its write together. |
| E13 | B0, B1, B2 | ❌ | ABORT of a DMA channel clears too early and can raise a late interrupt. |
| E14 | B0, B1, B2 | ROM | Sparse or misaligned UF2 files are not always written correctly. |
| E15 | B0, B1, B2 | 🟡 | A corrupted ACK of an IN transfer hangs the USB device until it is reset. mimop does not corrupt one by itself. Call `Rp2040System::corrupt_usb_in_ack()` while an IN packet waits for its handshake. |
| E16 | B0, B1, B2 | ✅ | USB host status can be lost while clk_sys is not at least 10 % faster than clk_usb. Inject it with `lose_usb_host_status()`. |

### RP2350 errata

| Erratum | Revisions | | Behaviour |
|---|---|:-:|---|
| E1 | A2, A3, A4 | ✅ | Low bits that rotate into the upper half set the OVERF flags of the interpolator. |
| E2 | A2, A3, A4 | ✅ | Writes to upper SIO registers also release the spinlock 0x80 below. |
| E3 | A2 | ✅ | In QFN60, GPIO_NSMASK controls the pad registers of other pins. A Non-secure access to a closed pad reads zero and its writes are ignored. |
| E4 | A2, A3, A4 | ❌ | System Bus Access of a debugger hangs while the clock of core 1 is gated in sleep. |
| E5 | A2, A3, A4 | 🟡 | Aborting a DMA channel can still trigger its CHAIN_TO. The window is one DMA cycle, because mimop has no transfer in flight. |
| E6 | A2, A3, A4 | ✅ | The R, W and X bits of the Hazard3 PMP are in reverse order. |
| E7 | A2, A3, A4 | ✅ | Hazard3 takes machine interrupts in U-mode only if `mstatus.MIE` is set. |
| E8 | A2, A3, A4 | ✅ | CHAIN_TO may not fire for transfers of length zero. |
| E9 | A2 | 🟡 | An input released from high can stay high despite its pull-down. Voltage and impedance are not simulated. |
| E10 | A2 | ROM | Copying a UF2 file to the drive fails with partition tables. |
| E11 | A2, A3, A4 | ✅ | Cleaning the XIP cache by set and way changes the tag of dirty lines. |
| E12 | A2, A3, A4 | ✅ | USB host status can be lost while clk_sys is not at least 10 % faster than clk_usb. Inject it with `lose_usb_host_status()`. |
| E13 | A2 | 🟡 | An invalid IMAGE_DEF before the valid one prevents booting. Without the ROM, mimop stops with a message if the first block loop of the flash has an IMAGE_DEF for the RP2040 there. It does not check rollback versions. |
| E14 | A2 | ROM | `connect_internal_flash()` ignores the chip select pin in FLASH_DEVINFO. |
| E15 | A2 | ROM | `otp_access()` applies wrong permissions to pages 62 and 63. |
| E16 | A2 | ❌ | Disturbing USB_OTP_VDD corrupts OTP reads. |
| E17 | A2, A3, A4 | 🟡 | A guarded read of one ECC row in the OTP also checks the next row. mimop corrects single-bit errors and faults on others. Not reproduced for SBPI programming. |
| E18 | A2, A3 | ROM | An invalid FLASH_PARTITION_SLOT_SIZE prevents booting. |
| E19 | A2 | 🟡 | A reboot hangs if a bit of FRCE_OFF other than PROC1 is set. mimop stops core 0 there without running the assertion of the ROM. |
| E20 | A2 | ❌ | Fault injection during `reboot()` runs unsigned code. |
| E21 | A2 | ❌ | Fault injection in BOOTSEL mode reveals OTP data. |
| E22 | A2 | 🟡 | A block loop that returns to a block other than the first (“lollipop”) hangs the boot. Without the ROM, mimop stops with a message. |
| E23 | A2 | ROM | PICOBOOT GET_INFO returns zero for PACKAGE_SEL. |
| E24 | A2, A3 | ❌ | Swapping the flash contents together with fault injection runs unsigned code. |
| E25 | A2, A3 | ROM | A LOAD_MAP with sizes that are not whole words is not rejected. |
| E26 | A2, A3, A4 | ❌ | The random delays of the RCP show in the power consumption. |
| E27 | A2, A3, A4 | ❌ | Bus priorities apply to the wrong managers on the APB and FASTPERI arbiters. |
| E28 | A2, A3, A4 | 🟡 | The keys of pages 62 and 63 apply to the lock words 0–31 and 32–63. Not reproduced for SBPI programming. |
| E29 | A2, A3, A4 | 🟡 | A CSR write at a hardware breakpoint still takes effect, and again on resume. Reproduced for breakpoints that GDB sets, not for those that the firmware sets. |
| E30 | A2, A3, A4 | ROM | `reboot()` with a delay of zero does not reboot. |
| E31 | A2, A3, A4 | 🟡 | A bus fault of `cm.popret` or `cm.popretz` stores a wrong mepc. The datasheet does not say which, so mimop halts at the instruction. |

The names of RP errata on the command line start with the chip, for example `RP2350-E2`. The
source is the errata appendix of each datasheet. ROM errata cannot be turned on or off.

## RP2040 and RP2350

Byte and halfword stores to IO registers drive the full word before XOR, SET or CLR. For example, writing byte `0x3c` to PWM CC at offset 1 writes `0x3c3c3c3c`. On RP2350 the same store at offset `0x4001` writes `0x00003c00`. CPU, DMA and debugger stores use the same rule. USB DPSRAM retains its other bytes. RP2350 SHA-256 WDATA consumes only the transferred bytes.

Pico and XIAO RP2040 use QFN56. Pico 2 and XIAO RP2350 use QFN60. The RP2350 SoC also supports QFN80. Saved states include the MCU, revision, package and resolved errata.

pico-sdk and embassy-rp firmware runs unmodified on the RP2040 and on the Cortex-M33
cores of the RP2350. On the [Hazard3 cores](#rp2350-risc-v), rp235x-hal firmware does.

GDB sees both cores as threads, with the registers of both security states on the RP2350.
See [debugging](debugging.md) for the separate probe-rs chip names.

### USB host

RP2040 and RP2350 firmware can talk to [USB devices](connecting.md#usb-devices)
at full or low speed, directly or through a hub. Firmware starts transfers on EPx
and can ask the controller to poll up to 15 interrupt endpoints in the background.

mimop times packets without bit stuffing or cable delay, treats undriven lines as
low and samples packets at the token. It uses the minimum two-bit gap and a
16-bit response timeout (17 with `MULTI_HUB_FIX`). `SIM_TIMING` shortens frame,
reset and suspend timers by a factor of four. On RP2350 the retry count saturates
at 1023 and resets on START_TRANS, and SM_STATE reports idle (0), waiting (1)
or transferring (2). Call `lose_usb_host_status()` on either system to inject
RP2040-E16 or RP2350-E12 at the next frame or packet completion.

### USB device

The register audit covers RP2040 §§4.1.2–4.1.4 and RP2350 §§12.7.2–12.7.5.
ADDR_ENDP1–15, SOF_WR, INT_EP_CTRL, NAK_POLL, host commands, speed, host
interrupts and the polling interval are host-only.

<!-- support:begin rp-usb -->
| Device function | RP2040 | RP2350 | Scope and gaps |
|---|:-:|:-:|---|
| ADDR_ENDP, MAIN_CTRL, SIE_CTRL and SIE_STATUS | 🟡 | 🟡 | Address, enable, SETUP, EP0 controls and status. No simulation timing or serial line sampling |
| Endpoint enable, type, interrupt enables, aligned base | ✅ | ✅ | Control, bulk and interrupt use handshakes. Isochronous endpoints skip them |
| Both buffer halves | ✅ | ✅ | FULL, LAST, PID, AVAILABLE, length, selector reset and STALL. EP0 buffers start at 0x100 |
| Isochronous data and buffer 1 offset | ✅ | ✅ | Up to 1023 bytes, DATA0, strides of 128, 256, 512 or 1024 bytes |
| BUFF_STATUS, BUFF_CPU_SHOULD_HANDLE | ✅ | ✅ | Per-buffer and per-pair completion, queued second completion on clear |
| EP_ABORT, EP_ABORT_DONE, EP_STALL_ARM, EP_STATUS_STALL_NAK | ✅ | ✅ | Per direction, abort cancels pending ownership immediately, SETUP disarms EP0 |
| SOF_RD, INTR, INTE, INTF, INTS | ✅ | ✅ | Frame read clears SOF, status sources, mask and force |
| Bus reset, suspend and resume | 🟡 | 🟡 | Reset clears address and selectors. Three milliseconds without SOF suspends the device. Host and device resume restart frames. No K signalling duration |
| Transaction errors | 🟡 | 🟡 | Overflow, PID and missing ACK. Inject CRC, bit stuffing, sequence and timeout errors during a pending transaction. No bitstream decoding |
| USB_MUXING, USB_PWR | 🟡 | 🟡 | VBUS and overcurrent use GPIO function 9 on RP2040 or 10 on RP2350, or register overrides. VBUS output override, external PHY and digital pad routing warn |
| USBPHY_DIRECT, USBPHY_DIRECT_OVERRIDE, USBPHY_TRIM | 🟡 | 🟡 | Digital DP/DM drive, differential mode, power down, pull-ups and RX readback. Pull-down overrides, trim and slew adjustments warn. No overvoltage or current limits |
| Clocks and wake | 🟡 | 🟡 | Loss of 48 MHz detaches the link. IRQ delivery depends on clock gates. RP2350 DP/DM can wake DORMANT through GPIO bank 1. No phase model or LPOSC recovery |
| PHY_ISO, SWAP_DPDM, USBPHY_AS_GPIO, LINESTATE_TUNING | · | 🟡 | Isolation, swapped polarity and GPIO mode interrupt the full-speed link. SIO and IO_QSPI interrupts work in GPIO mode. DEV_LS_WAKE_FIX responds to traffic. No filter delays, double-read races or serial recovery timing |
| SOF_TIMESTAMP_RAW/LAST, SM_STATE, DEV_SM_WATCHDOG | · | 🟡 | Bus time and token-to-handshake watchdog. Internal state encodings and sub-bit transitions unavailable |
| Short OUT, EP_TX_ERROR, EP_RX_ERROR | · | 🟡 | Short packet stop, timeout count and sequence/transaction flags. No serial decode stages |
| Virtual host | 🟡 | 🟡 | All configuration descriptors, raw transfers, HID and single-sector bulk-only storage. No automatic class discovery beyond CDC, hub support or error recovery for storage |
<!-- support:end -->

The manuals do not specify a complete bus-reset register image, the latency
of abort acknowledgement or the numerical device state-machine encodings.
The packet model preserves DPRAM and latched completions on bus reset.

USB clock loss and unplugging cancel in-flight work. RP2350 §12.7.2.2.3 describes
waking the USB controller from **bus suspend**. For chip DORMANT, configure
`USB_MUXING.USBPHY_AS_GPIO` and `IO_QSPI.DORMANT_WAKE_INTE` and drive the pins
with `Rp2350System::set_usb_gpio_input(dp, dm)`. The documented wake sources
do not include an independent LPOSC-powered USB packet receiver.

#### Using the virtual host

`--usb` still opens the first CDC ACM function. In Rust, plug the cable using
`UsbHost::set_cable(true)`, run to `Ready` or `NoCdc`, inspect `configurations()`,
then call `submit(Transfer)`. Advance virtual time and consume `result()` before
submitting again. The host selects the first configuration initially.
`Transfer::configuration`, `alternate`, `string`, `set_report` and `control` use EP0.
`In` and `Out` carry bulk or interrupt data, including HID reports. Supply the
endpoint address with direction and its maximum packet size. For `Iso`, supply
the OUT data or an IN array with enough space. `Sector` uses READ(10) or
WRITE(10) on LUN 0 with 64-byte bulk endpoints and checks the status wrapper.
Each command transfers one 512-byte block. Use a disposable image for writes.

The following JSONL sends a vendor bulk packet and checks its echo on EP2.
The example ticks assume the firmware has configured the device by tick 30000000.

```jsonl
{"tick":0,"usb":"plug"}
{"tick":30000000,"usb":"transfer","transfer":{"out":{"endpoint":1,"size":64,"data":[42]}}}
{"tick":31000000,"usb":"expect","bytes":[]}
{"tick":32000000,"usb":"transfer","transfer":{"in":{"endpoint":130,"size":64,"length":64}}}
{"tick":33000000,"usb":"expect","bytes":[42]}
```

Rust scenarios take `s.usb(UsbInput::Transfer(...))`. TypeScript takes
`s.usb({transfer: {in: {endpoint: 130, size: 64, length: 64}}})` followed by
`s.usb({expect: [42]})` after advancing time. Use `{"tick":34000000,"usb":"event","event":"suspend"}`
for bus events. Other values are `resume`, `reset`, `crc`, `bit_stuff`, `timeout`
and `sequence`. Error injection requires an outstanding transaction.

#### USB boot

A chip without a program in flash, or one reset with BOOTSEL held, enters BOOTSEL mode and shows a
USB drive, `RPI-RP2` or `RP2350`. A UF2 file copied there goes to flash, or to RAM, and the chip
restarts into it. In the [browser](browser.md#bootsel-mode), drop the file on the page.

mimop can do this without a boot ROM image. It then checks the family, addresses and block numbers
of the file as the boot ROM does, but there is no USB traffic. Flash with a partition table, and
BOOTSEL mode with the drive switched off, need the boot ROM image. With the
[real boot ROM](debugging.md#boot-roms), the ROM itself provides the drive and the PICOBOOT
interface, and `mimop run fw.uf2 --boot rom-usb` copies a UF2 file to that drive and runs it.

### Cores and boot

<!-- support:begin rp-cores -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| Both Arm cores | ✅ | ✅ |
| Hazard3 (RISC-V) cores | · | 🟡 |
| GPIO coprocessor (CP0) | · | ✅ |
| Double-precision coprocessor (CP4 and CP5) | · | ✅ |
| Redundancy coprocessor (CP7) | · | ✅ |
| RUN reset and brownout injection | ✅ | ✅ |
| Glitch detector and CHIP_RESET | · | ✅ |
| Real boot ROM | ✅ | ✅ |
| USB boot (BOOTSEL) | ✅ | ✅ |
| `SLEEPONEXIT`, `SEVONPEND` | ✅ | ✅ |
<!-- support:end -->

An Arm ELF starts at its vector table with flash already set up, without running the boot
ROM. The ROM functions available in this mode are:

- **RP2040**: lookup, flash, memory, bit operations and the versioned SF and SD
  tables (§2.8.3.2). `reset_usb_boot` enters [BOOTSEL mode](#usb-boot). Scientific functions use host math.
  Exact ROM rounding near range limits and the sign of infinities substituted
  for NaNs are unverified. Out-of-range trigonometric calls halt.
- **RP2350**, Arm and RISC-V: lookup, flash erase and program, `otp_access`, `reboot`,
  `bootrom_state_reset`, `set_bootrom_stack` and `get_sys_info(CHIP_INFO)`, which reports a
  device ID of zero. `reboot` can enter [BOOTSEL mode](#usb-boot).

With the [real boot ROM](debugging.md#boot-roms), all ROM functions are available, on the RP2350
on both architectures.

RP2040 Rescue DP assertion records HAD_PSM_RESTART. DirectElf acknowledges
the restart flag and halts on release. RomFlash leaves acknowledgement to the ROM.

RP2040 §2.4.2.9 limits `AIRCR.SYSRESETREQ` to the requesting processor
core. The other processor, debug and PMU retain state. Unmapped CPU accesses
raise HardFault under the default delivery policy. RP2350 firmware and the
Arm probe share each core's DWT cycle counter (§3.7.5, Table 150).

The RP2350 DCP executes all instructions in §3.6.2.5. Each core has separate
Secure and Non-secure registers. SDK interrupt handlers can test the engaged
flag and save only an active instance. The datasheet omits the reciprocal
and inverse square root table entries, the raw status layout and the
version value. The model computes Q31 seeds, uses the SDK save protocol
and returns version zero. Raw reads and fast math can differ from hardware.

RCP uses the §3.6.3.6 generators and output bits 6–0. The text leaves open
whether to sample before or after advancing the generators and whether a
failed check advances them. The model samples first and advances on success.
The instruction listing and SDK use odd parity despite §3.6.3.3 specifying even
parity. A salt write from core 1 faults. The text assigns writes to core 0
without specifying the result on core 1. Faults raise NMI on both cores. An RCP instruction after that stalls its core until a
reset, such as that of the watchdog. mimop halts and reports the first fault when both cores have stalled and no watchdog runs.

Use `run_pin_reset()` or `inject_brownout()` at a step boundary. RP2350 also
accepts `inject_glitch(0..=3)`. A forced detector event latches its status
and resets the chip when armed. POWMAN tracks reset sources, including RUN,
BOR, watchdog and P1 wake. `glitch_sensitivity` reports the effective
two-bit setting to the host. Injection represents a detector firing.
The reset lasts the nominal 120 µs. Table 1006 gives ARM precedence
over DISARM, while §10.9.2 requires DISARM to be inactive. The model
follows Table 1006. Voltage ramps, physical trigger thresholds and
simultaneous reset causes are unspecified.

### SIO on the RP2040 and RP2350

<!-- support:begin rp-sio -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| GPIO access, FIFO between the cores, spinlocks | ✅ | ✅ |
| Integer divider | ✅ | · |
| Interpolators, with blend and clamp mode | ✅ | ✅ |
| Doorbells, RISC-V software interrupts and timer | · | ✅ |
| Secure access to the Non-secure SIO mirror | · | ✅ |
| TMDS encoder | · | ✅ |
<!-- support:end -->

At `0xd0020000` Secure code sees the Non-secure FIFO, spinlocks and
doorbells. GPIO access follows the pin masks and interpolators follow
`PERI_NONSEC`, as does the TMDS encoder of each core.

### RP2350 RISC-V

A RISC-V ELF starts on core 0 and can launch core 1, as on the Arm cores. Each core samples
`ARCHSEL` when it leaves its reset, so firmware can restart one or both of them in the other
architecture. The boot ROM returns to the architecture of the image in flash.

<!-- support:begin rp2350-riscv -->
| | Support | Details |
|---|:-:|---|
| Both cores, also one Arm and one RISC-V core | ✅ | |
| Peripheral, timer and software interrupts, nesting | ✅ | |
| FIFO, doorbells, spinlocks, `h3.block` and `h3.unblock` | ✅ | |
| ROM functions | ✅ | All of them with the real boot ROM. Without it, those listed for the Arm cores |
| Real boot ROM | ✅ | |
| Switching between Arm and RISC-V at a reboot | ✅ | `ARCHSEL`, `reboot()`, the architecture of the image, and the OTP flags |
| GDB | ✅ | CPU watches include LR, SC and read-modify-write atomics. DMA is excluded |
| probe-rs | 🟡 | GPR commands, two-word program buffer subset, SBA and four execute triggers. Flash loading unverified |
<!-- support:end -->

Firmware on one RISC-V core runs about as fast as on an Arm core. With both cores running,
it is several times slower.

### GPIO

<!-- support:begin rp-gpio -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| Pull-up, pull-down, input and output enable | ✅ | ✅ |
| Pad isolation (`ISO`) | · | ✅ |
| Edge and level interrupts of the GPIO pins | ✅ | ✅ |
| Edge and level interrupts of the QSPI pins | ✅ | ✅ |
<!-- support:end -->

**Buttons.** For a button wired to ground, enable the input and the pull-up in
`PADS_BANK0`; on the RP2350, also clear `ISO`. Drive the pin low to press the button and
release it to read high again.

**Pin level.** An enabled output takes priority over an external drive. Without either,
the pulls decide:

| Pull-up | Pull-down | Level |
|:-:|:-:|---|
| on | off | high |
| off | on (after reset) | low |
| on | on | the last level |
| off | off | low |

`OD` disables the output, and `IE=0` makes the input read zero. The RP2350 starts
isolated with the input disabled. Setting `ISO` freezes the current pad settings.

With erratum RP2350-E9 (revision A2), an input released from high can stay high despite
the internal pull-down. The emulator keeps it high until something drives it low or the
input is disabled.

**Interrupts.** Each core can enable edge and level interrupts for GPIO0–29 on the
RP2040 and GPIO0–47 on the RP2350, and an output can trigger its own interrupt. On the
RP2350, `GPIO_NSMASK` selects the Secure or Non-secure interrupt line. Clear stale edges
before enabling a pin, as the Pico SDK and Embassy do: edges are not tracked while no
interrupt is enabled. The `DORMANT_WAKE`
mask of each bank selects wake events independently of the interrupt enables.

**QSPI pins.** They work as GPIO pins too, with their own interrupt `IO_IRQ_QSPI`. The
Pico SDK has no function for it, so use the registers in `io_qspi_hw`. The BOOTSEL
button is on SS: run from RAM and release SS with `OEOVER` or select SIO, and a press
gives a falling edge that can wake a core from `WFI`. The interrupt bits of SS start at
bit 4 on the RP2040 and at bit 12 on the RP2350, whose bank also contains USB DP and DM.
While a pin carries flash traffic, the emulator does not produce its waveform. Enabling
an edge or level interrupt that depends on it halts, or prints a warning with
`--mmio lenient`.

### UART, SPI and I2C

<!-- support:begin rp-serial -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| **UART**: asynchronous mode, DMA, interrupts | ✅ | ✅ |
| UART flow control (RTS and CTS) | ✅ | ✅ |
| **SPI**: master in Motorola format, 4 to 16 bits, DMA, interrupts | ✅ | ✅ |
| SPI slave | ✅ | ✅ |
| SPI in Microwire or TI format | ✅ | ✅ |
| SPI receive timeout interrupt | ✅ | ✅ |
| **I2C**: master and target with 7-bit addresses, DMA, interrupts | ✅ | ✅ |
| I2C 10-bit addresses, general call, START byte | ✅ | ✅ |
| I2C arbitration between masters | ✅ | ✅ |
| I2C SMBus, PMBus, hardware bus clear | · | · |
<!-- support:end -->

RTS and CTS are active low. The terminal paces input against the RX watermark
when RTSEN is set. See [RP and STM32 serial wiring](connecting.md#rp-and-stm32-serial-wiring) for
connections between ports and external SPI masters. Motorola SPI is timed by
frame, so a VCD does not show individual Motorola bits. Microwire and slave
internal loopback are unsupported.

The UART divisors take effect with the next write of `UARTLCR_H`, as on the chip: the SDK
function `uart_set_baudrate` does this.

The I2C clock follows the SCL counts, the spike filter and the fixed cycles of the
controller. `IC_SDA_SETUP` delays the clock after a stretched read. `IC_SDA_HOLD` has no
visible effect, because the model moves whole bytes. Both controllers support
7-bit and 10-bit addresses. Disable the controller before changing `IC_TAR`.
A host request uses a 7-bit address. Address zero sends a general call write.
Masters starting on the same tick arbitrate on the address, data and read ACK.
The first differing bit decides the winner. The loser sees the result at the
byte boundary. A losing host receives only the ACKs and data completed before
it lost. STOP or repeated START competing with data or each other halts execution
(RP2040 §4.3.8, RP2350 §12.2.8).

The Pico SDK register headers for both chips set `I2C_DYNAMIC_TAR_UPDATE`,
`IC_SMBUS` and `IC_BUS_CLEAR_FEATURE` to zero. The generic bus clear procedure
in RP2040 §4.3.13 and RP2350 §12.2.13 has no control or timeout registers on
these chips. `IC_COMP_PARAM_1` reads as zero.

To connect devices, see [SPI and I2C components](connecting.md#spi-and-i2c-components)
and [I2C targets](connecting.md#i2c-targets). A
[component written in Rust](connecting.md#components-written-in-rust) must be on
GP0–GP29. The I2C master checks that both pins select I2C and read high, and a custom
target can return extra peripheral clock cycles from `I2cTarget::stretch_cycles`
before each data byte. The default is zero.

### Flash controller and XIP

<!-- support:begin rp-flash -->
| Function | RP2040 (§2.6.3, §4.10) | RP2350 (§4.4, §12.14) |
|---|---|---|
| Serial controller | ✅ SSI FIFO, single, dual and quad transfers, addresses through 60 bits | ✅ CS0 and CS1, direct FIFO, programmable phase widths and SDR/DTR timing |
| Mapped reads | ✅ Lookup, allocate and bypass aliases, timed SSI misses in exact mode | ✅ ATRANS, uncached and untranslated windows, ACCESSCTRL |
| XIP_CTRL and maintenance | ✅ Flush waits, status polling and line invalidation | ✅ Way partitioning, permissions, pin, invalidate and clean |
| Cache as SRAM | ✅ Mirrored RAM, retained data and write-to-read wait state | ✅ Physical pin replacement, clean fills in exact mode |
| NOR programming | ✅ Page program, erase and timed BUSY | ✅ Page program, erase and timed BUSY |
<!-- support:end -->

The default model skips clean flash fills. After an SSI or QMI program or
erase it treats **every changed eight-byte line** as resident until invalidated.
Hardware only retains old bytes on a hit. This makes a missing flush reproducible.
The first stale read prints its address. Use `--xip-strict` to stop on a stale
CPU read. During stale lookup, flash data reads use the slower bus path.
RP2040 closes the direct mapping when lookup becomes necessary.
Line maintenance invalidates the corresponding decoded addresses in all four mirrors. RP2350 instruction fetch windows stop before a stale or pinned line.
A manual RP2040 flush clears tags immediately and
reports ready after 1,025 ticks, approximating the specified “just over 1024”
cycles. Reading FLUSH waits for completion. Reads of the 0x12 alias refresh
a stale line. Reads of the 0x13 alias leave it untouched.

Select `--xip-cache-exact` to track clean fills and enable the saturating
CTR_ACC and CTR_HIT registers. The default mode warns on counter access.
RP2040 alternates ways per set because its replacement policy is unspecified.
RP2350 exact mode uses a saved xorshift32 generator seeded with 1. Counters
count XIP bus requests, including instruction reads and uncached requests.
Prefetches count when the CPU issues a bus request. RP2350 §3.7.4.9.12 gives
a typical eight-byte lead but does not specify a speculative fetch schedule.
Both options are saved. In a
`mimop.toml` board entry use `xip_cache_exact = true` or `xip_strict = true`.
The system API is `configure_xip_cache(exact, strict)` after loading the image,
before the first instruction.

For RP2040 and RP2350, poll the external NOR status register to wait for
program or erase completion. XIP cache invalidation is a separate operation.
Timed serial transactions use typical program and
erase durations from the AC characteristics of the flash chip that the
[board](boards.md) carries, such as the [W25Q16JV](https://akizukidenshi.com/goodsaffix/w25q16jv.pdf#page=63). Array bytes change before BUSY clears. Direct boot ROM
shortcuts skip the serial delay.

On RP2350, use `--component aps6404` for 8 MiB of PSRAM on QMI CS1.
Select CS1 in direct mode, send 0x35 to enter QPI, then configure M1 for
quad reads (0xeb) and writes (0x38) and set WRITABLE_M1. Clean a dirty line
before reading its contents through an uncached alias. Invalidation discards
dirty bytes. In default mode write misses alternate ways within each set. Clean reads
do not advance replacement, so eviction order differs from silicon. Pinning
selects a physical way with bit 13 and preserves the bytes in that slot.

RP2040 Table 600 covers FIFO addresses through 60 bits. The model uses
right-aligned words with the high part first. The datasheet does not specify
the order of multiple address words. Mapped XIP has a separate 32-bit
address limit (§4.10.10.6.1). In exact mode a configured SSI miss charges
the instruction, address, wait and payload clocks at the selected divider.

RP2350 exact mode times the QMI phases separately. DTR halves the SCK rate
and transfers the address, suffix and payload on both edges. Selecting DTR
warns because the attached NOR and APS6404 cannot reply in that mode.
Mx_TIMING controls setup, hold, sample delay, divisor, sequential bursts,
page boundaries and select and deselect limits. Outside exact mode the
registers retain their values and the first timing change prints a warning.
The attached devices support SDR only. A DTR read returns undriven bytes.
Direct FIFO state, outstanding
waits and the current burst survive save and restore. The instruction model
charges latency by delaying the next instruction. Register effects of the
issuing instruction can already be visible during the wait.

ACCESSCTRL gates the XIP aperture and the QMI, XIP_CTRL and XIP_AUX registers.
DMA uses the channel security level. Hazard3 U-mode and forced Non-secure
core 1 use the Non-secure cache controls. With SPLIT_WAYS, Secure accesses
use way 0 and Non-secure accesses use way 1. Maintenance requires Secure
access at reset. Setting MAINT_NONSEC explicitly permits Non-secure maintenance
(§4.4.1.1).

### DMA and PIO

<!-- support:begin rp-dma -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| **DMA**: all channels, control blocks, rings, byte swapping | ✅ | ✅ |
| DMA sniffer, pacing timers, priority | ✅ | ✅ |
| Reverse and double-stride addressing, self-trigger, endless mode | · | ✅ |
| DMA requests from PWM wrap | ✅ | ✅ |
| DMA requests from the XIP stream FIFO | ✅ | ✅ |
| DMA requests from SHA-256 | · | ✅ |
| DMA MPU, security levels of channels and interrupts | · | ✅ |
| **PIO**: all blocks | ✅ | ✅ |
| PIO version 1: new instructions, interrupts between blocks, random FIFO access, `GPIOBASE` | · | ✅ |
| PIO sticky output and output-enable (`EXECCTRL`) | ✅ | ✅ |
<!-- support:end -->

DMA reaches the same peripheral registers as the CPU, including the atomic aliases. An
access to SIO or the PPB is a DMA bus error. The timing is simplified: overlapping bus
phases, delayed error addresses and contention for SRAM banks are missing, and so are the
address corrections of RP2040-E12 and the late abort interrupt of RP2040-E13.

A PWM wrap adds one request per period, whether or not its interrupt flag is set. A
channel holds up to 63 requests and drops them when a new sequence or an abort starts.
The XIP stream of the RP2350 refills its two-word FIFO at once. A channel that waits for
CoreSight (DREQ 53) consumes words from the eight-entry capture FIFO. Supply
TPIU output edges with `Rp2350System::sample_trace` and enable DMA access in
ACCESSCTRL.CORESIGHT_TRACE. The FIFO starts held in flush (§3.5.7.3).

With `OUT_STICKY`, the most recent OUT or SET to pins or directions keeps
competing with writes from other state machines. The highest numbered machine
wins per pin, independently for level and direction. Side-set wins within one
machine. With `INLINE_OUT_EN`, a zero at `OUT_EN_SEL` in the OUT data releases
the write. SM_RESTART also releases it. Without another writer the pad latch
keeps its value.

On the RP2350, each block sees GPIO0–31 or GPIO16–47 according to `GPIOBASE`.
Inputs pass through two system clocks of synchronisation unless the corresponding
`INPUT_SYNC_BYPASS` bit is set.

### Security on the RP2350

<!-- support:begin rp2350-security -->
| | RP2350 |
|---|:-:|
| Secure state | ✅ |
| Non-secure code | ✅ |
| `ACCESSCTRL` for the CPU and DMA | ✅ |
| `ACCESSCTRL` between the PIO blocks | ✅ |
| DMA MPU (`MPU_CTRL`, `MPU_BAR`, `MPU_LAR`) | ✅ |
| `SECCFG_CHx`, `SECCFG_IRQx`, `SECCFG_MISC` | ✅ |
<!-- support:end -->

The Cortex-M33 cores implement the Security Extension of Armv8-M: SAU and IDAU, the banked
registers, MPUs and exceptions of both states, calls through `SG` veneers and `BLXNS`, and
`SecureFault`. A SecureFault, or a BusFault of a Secure peripheral, is taken by the firmware as on
the chip. Code starts in Secure state with the SAU off, so firmware that does not use TrustZone is
not affected.

`ACCESSCTRL` and the DMA MPU check each transfer with the security level of its channel. A
denied read or write is a DMA bus error.

Non-secure code, debuggers and DMA channels read zero in the SIO, IO, interrupt and pad registers of pins
outside `GPIO_NSMASK` and cannot change them. A PIO block that allows Non-secure access reads zero on these pins.
Between blocks with different security settings, neighbour IRQ status reads zero
and IRQ writes and CTRL commands have no effect. A Non-secure pin cannot select a
Secure-only peripheral. Granting access to the pin also clears an existing
Secure-only selection to the null function (0x1f).

### Deep sleep on the RP2040 and RP2350

<!-- support:begin rp-sleep -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| SLEEP: `SLEEP_EN` stops peripheral clocks while both cores sleep | ✅ | ✅ |
| DORMANT: the oscillator stops, a GPIO or QSPI pin wakes the chip | ✅ | ✅ |
| Wake-up by the RTC (RP2040) or the AON timer (RP2350) | ✅ | ✅ |
| Infrastructure gates, PSM and wake timing | ✅ | ✅ |
| POWMAN P0 and P1: cores and SRAM lose power | · | 🟡 |
<!-- support:end -->

- **SLEEP** selects `SLEEP_EN0/1` while both cores sleep and DMA is idle. An unstarted
  core 1 counts as asleep. Either core waking restores `WAKE_EN0/1`. The RP2040 needs
  `SCR.SLEEPDEEP`. The RP2350 accepts ordinary Arm sleep unless `LIGHT_SLEEP` is set,
  Hazard3 `wfi`, and `h3.block` with `MSLEEP.SLEEPONBLOCK` and `DEEPSLEEP`.
- Both chips gate DMA, ADC, PIO, PWM, timers, UART, SPI, I2C and USB. The RP2040 also
  gates the RTC. The RP2350 adds TICKS, HSTX, SHA256, TRNG and POWMAN. Keep
  `CLK_REF_TICKS` and the selected TIMER clock on for an RP2350 timer wake. Keep
  both UART clocks on for a serial wake.
- External I2C masters and devices on either side of a wiring link keep running.
  A gated controller misses addresses and data until the next START or repeated START.
  Neither datasheet specifies frozen output levels. The emulator holds the last
  byte-boundary levels, so an existing SCL stretch persists but a gated target
  cannot start a stretch or ACK. After 5,000,000 system ticks waiting for SCL,
  the host returns the ACKs and bytes collected so far. This timeout belongs to
  the emulated host.
- An external SPI master gets an undriven response for each missed frame.
  Paced UART input reports a disabled receiver while gated. Previously queued
  frames keep their arrival times. The emulator flags overrun for arrivals
  missed while gated, including unpaced input. Gating USB looks like a disconnect
  to the host and restarts connection detection when the clock returns.
  PIO, PWM and ADC sample current input levels when they resume.
- **Clock gates**: every bit of `SLEEP_EN` and `WAKE_EN` takes effect, including those of the
  bus fabric, ROM, XIP, each SRAM bank, SIO, TICKS and the watchdog. A wake-up restores the clocks
  at once. RP2350 Arm sleep adds five restart cycles unless LIGHT_SLEEP keeps the clocks requested.
  Hazard3 deep sleep adds one cycle.
- **Access to a stopped block** is a bus error. On the RP2040 the bus fabric and CLOCKS keep their
  clock while a core is awake. On the RP2350 an access to ADC, `HSTX_CTRL`, OTP or POWMAN also
  crosses into the clock of that block. Without that clock the APB bridge gives up after 65,535
  cycles, and every other APB access waits behind it. ADC and `HSTX_CTRL` therefore need `clk_adc`
  and `clk_hstx`, which are off after reset.
- **PSM**: a stage that `FRCE_OFF` holds in reset also resets every stage behind it, in the order of
  the register bits. `FRCE_ON` keeps an RP2040 stage on and has no effect on production RP2350 parts.
  Blocks in reset answer with a bus error, and the processors wait for the release. The datasheets
  give no startup times, so a released stage is ready one tick later.
- **DORMANT**: execution goes on after the oscillator has restarted. The watchdog stands
  still meanwhile, and a debugger cannot wake the chip. XOSC uses STARTUP.
  Neither datasheet gives a restart time for the ROSC, so it runs again after one of its
  periods.
- **RTC** wake-up needs an external clock on `CLK_GPIN0` or `CLK_GPIN1`. Use `--gpin0-hz`
  or `--gpin1-hz`, `gpin0_hz` or `gpin1_hz` in `[[boards]]`, or
  `Rp2040System::set_gpin_hz`. The CLI overrides the corresponding project value.
- **AON timer**: it runs from the LPOSC or the XOSC at the nominal frequency, or from pulses
  on a GPIO. With DRIVE_LPCK, rising edges on GPIO12, 20, 14 or 22
  replace the LPOSC input to the timer. The power sequencer does not count
  individual LPCK edges.
- **POWMAN**: from P1, a pin, a CoreSight power request or the timer restarts the firmware from the boot ROM, the flash
  or SRAM that kept its power. SRAM without power loses its contents. SEQ_CFG applies the selected VREG and BOD
  entry and exit settings on switched-core transitions. BOD.EN gates injected events.
  Rail voltages, detection thresholds, LPOSC trim, POW_FASTDIV and POW_DELAY
  timing are unmodelled. Enabling EXT_CTRL GPIO sequencing halts execution.

When nothing inside the chip can wake it, the run goes on to its timeout and reports that
it waits for external input. Change a pin with a scenario, `--input`, the browser or
`mimop serve`.

### Other peripherals

<!-- support:begin rp-other -->
| | RP2040 | RP2350 |
|---|:-:|:-:|
| Timers, PWM, ADC, watchdog | ✅ | ✅ |
| RTC | ✅ | · |
| [USB device](#usb-device) | 🟡 | 🟡 |
| USB host | ✅ | ✅ |
| SHA-256 | · | ✅ |
| TRNG (deterministic numbers) | · | ✅ |
| OTP | · | ✅ |
| HSTX | · | ✅ |
| Bus priority and performance counters (BUSCTRL) | 🟡 | 🟡 |
| NMI mask | ✅ | ✅ |
| External GPIO synchronizer bypass (SYSCFG) | 🟡 | 🟡 |
| Memory power-down and retention (SYSCFG) | ✅ | ✅ |
| DBGFORCE and debug pins | 🟡 | 🟡 |
| Clock frequency counter | ✅ | ✅ |
| `clk_sys` at the frequency that the firmware sets | ✅ | ✅ |
| Clock resuscitation (RESUS) | ✅ | ✅ |
| TBMAN.PLATFORM | ✅ | ✅ |
| XIP_AUX.QMI_DIRECT_TX read | · | 🟡 |
| DWT cycle counter | · | ✅ |
| GDB on the Arm cores | ✅ | 🟡 |
| Arm debug port (FPB, DWT and reset catch) | 🟡 | 🟡 |
| Trace capture FIFO and DREQ 53 | · | 🟡 |
| CTI | · | 🟡 |
| ITM software stimulus packets | · | 🟡 |
| Trace generation (ETM, DWT packets, funnel, TPIU) | · | ❌ |
<!-- support:end -->

The RP2350 Arm probe models local CTI application triggers and routes halt
and DWT events to debug request, restart and interrupt outputs. Cross-core
channels, ETM connections, firmware programming of the probe units and
internal TPIU output are missing. See the [debug audit](debugging.md#rp2350-debug-audit).
The TRNG takes the programmed time for its 192 bits: one sample every `SAMPLE_CNT1`
cycles, and about four samples for each bit unless the decorrelator is bypassed. The samples
come from a deterministic generator, so each run gives the same numbers. They are not
random, and firmware that needs unpredictable numbers must be tested on a chip. The
decorrelator and CRNGT checks run on these samples and raise their interrupts.
`AUTOCORR_STATISTIC` counts the tests, which always pass.

RP2350 §4.4.6 describes the TX FIFO write only. A read returns zero like
the QMI register, with no FIFO side effect. The chip read value is unspecified.

BUSCTRL counts routed transactions and same-tick conflicts. Equal priorities
rotate on monitored ports. RP2350 counts exact QMI wait cycles on the
two striped XIP ports. ACK is immediate. Transfers retire in issue order
and losers wait on the following tick. Instruction accesses use emulator fetch widths. Downstream
wait states outside the QMI timing model are missing.
Firmware writes to BUSCTRL end the current CPU batch. Subsequent transfers use the new settings, including after a saved state is restored.
RP2040 FC0 integrates nominal input rates over the programmed interval
after mux delay. It tracks GPIN start, rate changes and loss. External
edge phase is unspecified. The result rounds down to 1/32 kHz.

**System clock.** The cores, the buses, DMA, PIO, PWM and the other users of `clk_sys` run at
the frequency that the firmware selects with the PLLs, the oscillators and the dividers.
Firmware that overclocks the chip therefore costs the host more work per second.
Use `--fixed-sys-clock`, or `fixed_sys_clock = true` in a `mimop.toml` board entry, to keep
`clk_sys` at 125 MHz on the RP2040 and 150 MHz on the RP2350. The registers still show what
the firmware wrote, and the clocks that do not come from `clk_sys` keep their rates.

Time in mimop is counted in ticks of 8 ns on the RP2040 and 1/150 µs on the RP2350, whatever
`clk_sys` does. With `--boot direct`, `clk_sys` starts at 125 or 150 MHz and follows the registers
from the first time that the firmware changes its frequency. With `--boot rom-flash` it starts
from the ring oscillator.

**Ring oscillator.** The frequency follows FREQA, FREQB, DIV and the range in CTRL. It starts at
6.5 MHz on the RP2040 and 11 MHz on the RP2350. The datasheets only give ranges for the rest,
so mimop takes the delay of a stage as the inverse of its drive strength. Supply voltage and
temperature have no effect. RANDOMBIT and the RP2350 RANDOM register return
a repeatable sequence, which makes two runs of one firmware equal.

`clk_sys` stops when its source stops: the PLL is switched off or reset, the crystal is
disabled or still starting, or the selected GPIO input carries no clock. The chip then stands
still. With RESUS enabled it continues from `clk_ref` after the timeout and raises the clocks
interrupt. Without RESUS, or when `clk_ref` is lost too, only a reset with RUN or a power
cycle restarts it, and mimop says so.

External GPIO, BOOTSEL and RP2350 USB GPIO edges reach SIO two cycles
later unless bypassed. Internal output loopback still has immediate readback.
RP2350 AUXCTRL stores the overrides and warns. The model lacks the POWMAN
clock switchover pulse, entropy mixing and OTP analogue supply detection. DBGFORCE selects the external or software drive through
`swd_inputs`. A host can supply SWDO via `set_swdo`. RP2040 `targetsel` includes
each programmed DAP instance ID. The datasheets refer SWD transactions to
Arm ADI. No built-in wire protocol engine drives SWDO. Powered-down memory retains its contents. Access
is blocked through the 20 ns restoration interval. The datasheets warn
of possible corruption without specifying the resulting data.

Firmware programs the OTP of the RP2350 with `otp_access()` of the boot ROM, which also works
without a ROM image, or through the SBPI bridge. Page locks, access keys, critical flags, debug
keys and the RMA flag act on the cores, the DMA and the debug probe. As on the chip, new locks,
keys and flags take effect at the next reset of the block. A device starts blank, except for the
locks and the device information that the factory programs; its chip ID and random number are
zero. The datasheet gives no programming time: a row takes 50 µs here. The array lives in the
emulated chip, so a saved state keeps it and a new run starts blank.

HSTX runs at the rate of `CLK_HSTX_CTRL` and `CLK_HSTX_DIV`. Firmware must
start that clock, as the SDK does. When it is faster than `clk_sys`, GPIO
traces show the last output of each system clock cycle. Either edge of
`NUDGE` delays the divider by one input cycle. The datasheet does not say when the command expander resets
the DC balance of its TMDS encoder. Here every raw command does.

## STM32

The H753 is an H743 with HASH and CRYP. The F446 also has USART3 and UART4/5.
It also has TIM6–8 and TIM12–14. ADC2 and ADC3 share the ADC prescaler and IRQ with ADC1.

Exceeding a clock or voltage limit prints a warning and continues. Pass
`--op-limits strict` to halt on it.

The access width matters for STM32 peripherals. A byte or halfword store
can change other bytes in the same register. Use the register width specified
for your MCU when writing firmware or changing a register in the debugger.

### Timers and watchdogs

<!-- support:begin stm32-timers -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Up-counting, compare, PWM | ✅ | ✅ | ✅ | ✅ | ✅ |
| Input capture | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA on update and compare | ✅ | ✅ | ✅ | ✅ | ✅ |
| Down- and centre-aligned counting, repetition and one-pulse | ✅ | ✅ | ✅ | ✅ | ✅ |
| Slave modes, input filters, encoder and ITR0–3 | ✅ | ✅ | ✅ / 🟡 | ✅ | ✅ |
| Complementary outputs, dead time, break and commutation | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA bursts, DMA on trigger and commutation | ✅ | ✅ | ✅ | ✅ | ✅ |
| LPTIM | ✅ | · | · | ✅ | ✅ |
| HRTIM | · | · | · | · | 🟡 |
| IWDG and WWDG, WWDG early warning, debug freeze | ✅ | ✅ | ✅ | ✅ | ✅ |
| IWDG refresh window | ✅ | · | · | ✅ | ✅ |
| IWDG in Stop and Standby | ✅ | ✅ | ✅ | ✅ | ✅ |
<!-- support:end -->

TIM counts up, down or on both slopes. A qualified TI or ETR edge can reset,
gate, start or clock a counter. Encoder mode reads the levels on both pins.
TI1S combines three pad levels by XOR. A TRC capture from an internal timer
samples CNT before a slave reset. With TI1F_ED it measures the time between two changes
of a Hall sensor. Input prescaling applies to these captures. OCxCE can hold the reference
low from a qualified ETR edge or the OCREF_CLR input until update. In one-pulse mode,
OCxFE starts the pulse at the trigger. UIFREMAP copies UIF to CNT bit 31
on G071, L476 and H7.

Timer links propagate in instance order within a tick. In a cycle, each route
delivers each edge polarity at most once per cascade. This ordering is a model
choice. Enable TRGO follows CEN and the gate in gated mode. MSM and ordinary
links share the same tick. The model omits sub-clock synchronization delays.

Advanced timers drive complementary outputs with dead time, off-state and
idle levels, break, automatic re-enable, locking and preloaded commutation.
TIM1 on G071 and TIM1/8 on L476 and H7 also have internal channels 5 and 6,
GC5C grouping and a second ADC trigger output. The model decodes the split
SMS and OCxM fields where available, including combined and asymmetric PWM
and retriggerable one-pulse modes. TIM DMA bursts transfer consecutive
register slots through DMAR in one service pass.

G071 and L476 have LPTIM1–2, H743 and H753 have LPTIM1–5. They support
one-shot and continuous operation, PWM and set-once outputs, external
counting, encoder and timeout modes. LSE and LSI keep a timer running in
Stop. With CKSEL set, Input 1 clocks the whole timer, so it counts pulses without an
oscillator and loses the first five edges after ENABLE. CKFLT and TRGFLT then still
need the internal clock. Comparators, RTC signals, SAI frames and other LPTIMs can be inputs
or triggers where the manual connects them.
ARR and CMP writes are acknowledged on the next kernel clock.

H743 and H753 HRTIM has a master and five timing units. CKPSC values 5–7
divide the timer or CPU clock by 1, 2 or 4. There is no DLL. The manual leaves the phase after a stopped prescaler change unspecified. The model starts a new divider period. Compare and
rollover events feed repetition, interrupt and DMA requests, the local, master and adjacent
timer set/reset selectors (RM0433 table 310) and ADC1R–4R. Capture accepts software, timer
compare and output events. PC6–8, PA8–12 and PG6–7 carry outputs A–E with polarity
and complementary dead time. Updates can drive the crossbar and capture CNT.
Synchronization inputs remain unsupported. CMP1CxR aliases CMP1 and REP
in one access (§37.5.20). Burst DMA walks the selected register bits in order and saves the cursor
between writes (RM0433 §37.3.21, figure 334). FLT1–5 sample PA15, PC11, PD4,
PB3 and PG10 on AF2. A qualified fault can disable selected outputs until software
rearms them. The model aligns samples to the clock grid and omits sub-clock
delays (§§37.5.58–59).

EEV1–10 take their pad inputs from RM0433 table 312. EEV6–10 support
digital filtering. ADC1R/3R see EEV1–5 and ADC2R/4R see EEV6–10 before
local blanking and windowing, even with counters stopped (§37.3.18).
Timing units can capture events, latch them during blanking and generate
a timeout at the end of a window (§§37.3.7–8, tables 314–315).
For edge-driven set/reset the model applies fast events in the current
tick. For regular events it uses the next sampling edge plus five clocks
within the range in table 313. It does not model jitter.

Burst mode supports single shots, continuous operation, preloaded compare
and period pairs, period interrupts and holding selected counters in reset.
The controller counts HRTIM rollovers or prescaled kernel clocks. Software,
master and timing-unit events and filtered EEV7/8 can trigger it. The latter
can wait for the following A or D period. TIM16/17 and TIM7 clock inputs,
the TIM7 trigger, live changes without preload and delayed idle entry with
dead time are unsupported (RM0433 §37.3.13, table 324 and §§37.5.47–50).

The chopper times the initial pulse at zero carrier duty. The phase of the
carrier after synchronization is unclear in figure 324. Nonzero duty and
chopping with dead time are unsupported. Remaining HRTIM gaps include
timing-unit preload and update gating, level-sensitive
external set/reset, internal event sources, external counter resets and
delayed protection (RM0433 §§37.3.7–8, 37.3.13–15, 37.5.27–38 and
37.5.51–53). The register audit is incomplete.

| HRTIM registers in RM0433 | Remaining restrictions |
|---|---|
| MCR, TIMxCR (§§37.5.1, 37.5.12) | Writes outside `0x263f001f` and `0x0606001f` respectively report unsupported control modes. Live prescaler changes are rejected. |
| SETx1R through RSTx2R (§§37.5.27–30) | Bit 1 (synchronization) and level-sensitive external output requests are unsupported. |
| EEFxR1/2, RSTxR (§§37.5.31–33) | Filters must be set before enabling the unit. Programmable counter reset sources are unsupported. |
| CHPxR, OUTxR (§§37.5.34, 37.5.37) | Only zero carrier duty is supported. Delayed idle entry, push-pull and delayed protection remain incomplete. |
| CR1, CR2 (§§37.5.39–40) | Software resets and updates are implemented. Update inhibition and ADC trigger register preloading are missing. |
| BMCR, BMTRGR (§§37.5.47–48) | BMCLK 6–8 and OCHPEV are unsupported. Burst output idle mode with complementary dead time is rejected. |
| EECR1–3 (§§37.5.51–53) | GPIO is routed. Timer outputs, analog watchdogs and OPAMP1 are unsupported. Sources with no producer remain inactive. |

#### Timer gaps by instance

TISEL, `TIMx_OR`, ETRSEL and the LPTIM options connect on-chip signals to the timer inputs.
The selected signal replaces the pad. A level that is present when firmware selects it
makes no edge. Internal clocks start with phase 0 at the selection. A clock faster than
the CPU is sampled at CPU ticks, so a prescaled HSE or MCO is needed to measure it.
Selecting a reserved source halts. A DCR burst that passes through DMAR also halts.

Break pin selection and polarity use AF1/2 or OR2/3 where implemented.
BRK2 has a separate flag and shares the break interrupt. Comparators and DFSDM watchdogs
pass through the same filter as the pads. The system break comes from these sources:

| System break | G071 | F103, F411, F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|
| HSE failure seen by the CSS | TIM1/15/16/17 | TIM1, F446 also TIM8 | TIM1/8/15/16/17 | TIM1/8/15/16/17 |
| Core lockup, PVD, flash double error | SYSCFG_CFGR2 | · | SYSCFG_CFGR2 | SYSCFG_CFGR |
| RAM error | SRAM parity | · | SRAM2 parity | ECC double error |

A source holds MOE clear while it is active and BKE is set. TIM1/8 report SBIF even
without BKE. The smaller timers and the F1 and F4 report BIF. For G071 TIM15 the model
follows the status register in RM0444 §25.4.13 despite the SBIF label in figure 261.
On H7 the system break also drives HRTIM SYSFLT. G071 supports active-low bidirectional
break on open-drain pads and software disarming.

These faults need a call from Rust, on `system`:

| Call | Effect |
|---|---|
| `inject_hse_failure()` | Stops HSE if CSSON and HSERDY are set. A SYSCLK from HSE moves to HSI (on L476 to the clock in STOPWUCK), and the NMI repeats until firmware clears the CSS flag. |
| `set_vdd_mv(mv)` | Sets the supply that the PVD of G071, L476, H743 and H753 compares, 3300 mV at the start. It sets PVDO and EXTI line 16. The ADC reference stays as it is. |
| `inject_sram_parity_error()` | Reports a parity error on G071 and L476 if the option bytes enable the check. It raises the NMI, on G071 also a HardFault. |

TIM channels, ETR, break pads and LPTIM routes were checked
against STM32_open_pin_data revision `45c04599` for the R packages and
H743ZI/H753ZI.

| Manual | Limits that remain |
|---|---|
| G071 RM0444 | COMP3 does not exist on this chip. Its selections stay inactive. |
| F446 RM0390 | TIM2 ITR1 can select TIM8 or USB OTG FS SOF. USB OTG HS is not emulated, so its SOF gives no trigger (§17.4.19). |
| H743/H753 RM0433 table 341 | TIM2 TS 8 and TIM3 TS 8 (Ethernet PPS) need PTP. TIM2 TS 9 and TIM5 TS 11 (OTG1 SOF) need a host on that port. Neither gives a trigger. OTG2 SOF and the FDCAN start of cycle do. |

The infrared interface (IRTIM) of G071 and L476, which combines TIM16 and TIM17, is not emulated.

The IWDG uses a nominal clock of 40 kHz on the F103 and 32 kHz elsewhere. It runs through
Stop and Standby unless the option bytes freeze it. The host sets them on the G071 and L476, the
firmware in `FLASH_OPTSR_PRG` on the H743 and H753.

After a reset, firmware can read the accumulated flags in `RCC_CSR` (`RCC_RSR` on the
H743 and H753) and clear them with `RMVF`. With `--verbose`, the CLI prints which
watchdog fired last and when. The `watchdog-reset` fault injects an IWDG reset.

On the H743 and H753, set `RCC_GCR.WW1RSC` before enabling WWDG1. Otherwise the emulator
reports a broken operating condition.

### Serial interfaces

<!-- support:begin stm32-serial -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| **UART**: asynchronous mode, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART flow control (RTS and CTS) | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART synchronous mode, half-duplex | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART LIN, IrDA, smartcard | ✅ | ✅ | ✅ | ✅ | ✅ |
| UART RS-485 driver enable, auto baud rate | ✅ | · | · | ✅ | ✅ |
| **SPI**: master, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| SPI slave | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| SPI half-duplex, receive-only | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| SPI hardware CRC | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| I2S | 🟡 | · | 🟡 | · | 🟡 |
| **I2C**: 7-bit master, DMA, interrupts | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C slave, 10-bit addresses, general call, arbitration | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C SMBus, PEC | ✅ | ✅ | ✅ | ✅ | ✅ |
| I2C address wake-up from Stop | ✅ | · | · | ✅ | ✅ |
| **USB device**: full speed, CPU transfers | · | ✅ | ✅ | ✅ | ✅ |
| USB isochronous transfers, remote wakeup | · | ❌ | ❌ | ❌ | ❌ |
| USB DMA, high speed | · | · | · / ❌ | · | ❌ |
| USB host | · | · | ❌ | ❌ | ❌ |
| CAN | · | ✅ | · / ✅ | ✅ | ✅ |
| Ethernet | · | · | · | · | ✅ |
| Ethernet PTP time stamps, IP filters, ARP offload, low-power idle and wake-up | · | · | · | · | ❌ |
<!-- support:end -->

[STM32 I2C targets](connecting.md#i2c-targets) support clock stretching,
interrupts and DMA. G071 I2C2 lacks SMBus and address wake-up (· for both).
For wake-up, enable address interrupts and WUPEN with the digital filter
disabled. Select HSI16 on G071 and L476, or HSI or CSI on H7.
The model compares transmitted bits in wire order and reports arbitration
at transfer boundaries. It models SCL holds and bus idle time for SMBus
timeouts. It does not simulate analog filtering, glitches or individual
SCL edges.

**SPI, I2S, SAI and SPDIFRX.** The pins carry every clock, select and data edge, so GPIO
inputs, [other controllers](connecting.md#rp-and-stm32-serial-wiring) and
[audio components](connecting.md#audio) can take part in a transfer. A slave drops an
unfinished word when it is deselected. The
CRC of the G071 and L476 needs frames of 8 or 16 bits.

| Function | Chips | Not emulated yet |
|---|---|---|
| SPI slave, half-duplex | All | Some changes of direction or NSS within a word. Extra clocks caused by the delay of SCK on the pad |
| SPI hardware CRC | All | Clocks that reach a slave while it is not selected should advance its CRC |
| I2S | F411 (SPI1–5), F446 and H7 (SPI1–3), G071 (SPI1) | Asynchronous start, disturbed WS, clock gates during a transfer |
| SAI | F446 and L476 (SAI1–2), H7 (SAI1–4, PDM on 1 and 4) | AC'97 codec handshake, exact release time of SD |
| SPDIFRX | F446, H7 | Behaviour with a noisy input |

The manuals leave some points open:

| Point | mimop |
|---|---|
| H7: first frame sent by a slave with an empty FIFO and UDRDET = 0 | The pin carries the underrun pattern, host transfers return no word |
| H7: NSS pulse (SSOM, MIDI) when TXDR is empty | Same pulse, then the clock waits for data |
| Release of MISO by a TI slave | Middle of the range in the manual |
| CRC registers of the H7 during a transfer | Value after the last complete word |
| First two PDM frames | Undefined samples. Discard them, as the manual says |

The F103, F411 and F446 use the SR/DR register interface. They support
8 or 9 slots including parity, fractional stop bits, mute with idle or address
wake-up, LIN breaks, synchronous master mode and single-wire half-duplex.
The F4 also supports 8× oversampling and single-sample reception. USART6
flow-control pins are unavailable on the modeled F4 packages.
G071 USART3 and USART4 use the basic feature set and share IRQ 29 with LPUART1.

Ordinary asynchronous transfers use frame deadlines. Wire observation adds
edges within a frame. See [UART flow control](connecting.md#uart-flow-control).

External GPIO changes on the selected STM32 RX pin feed the start-bit detector,
data and stop-bit samples and LIN break timer. In synchronous master mode the
selected CK edges sample RX. G071 and H7 also route slave CK and NSS. IrDA input uses
active-low pulses. The receiver accepts pulses that last two PSC cycles and
rejects shorter ones. The manuals allow either result between one and two cycles.

TX, CK and DE are visible in board GPIO snapshots on routed pins. This
includes smartcard NACK on TX. G071 and H7 use the selected NSS input
and all CPOL and CPHA combinations in synchronous slave mode.

L476 UART4 and UART5 use APB1 and DMA2. UART5 transmits on PC12 and receives on PD2.
F446 USART3, UART4 and UART5 use APB1 and DMA1.
UART4 and UART5 lack synchronous and smartcard modes on these chips.

| Mode | Support |
|---|---|
| RS-485 driver enable, receiver timeout, auto baud rate | On equipped v2 instances. RX edge measurements support all four patterns. Mode 3 checks intermediate edges against the adjacent vote windows at BR0. RM0444 §33.5.9, RM0351 §40.5.6 and RM0433 §48.5.9 leave the exact synchronization margin unspecified |
| Half-duplex | Local and external low levels share the same pad sampler, including LPUART. Decoded frames are injected past the pad and model equal-period overlap only |
| Synchronous mode | Master CK samples RX. G071 and H7 slave RX and TX follow CK and NSS pads. LBCL applies only to the master |
| Smartcard | CK follows GTPR.PSC. The TX pad carries data and parity NACK in both directions. A half stop skips the stop vote. A 1.5-bit stop is checked one bit after the parity slot. TC waits for guard time on success |
| Smartcard on v2 | SCARCNT controls retries. TCBGT precedes TC where available. Receiver timeout covers block and character waits. EOBF counts BLEN + 4 characters. MSBFIRST and DATAINV select inverse convention and keep parity in the final slot |
| IrDA | TX pulse timing on the observed wire. RX accepts SIR pulses or decoded frames |
| Sampling | `push_timed_rx` samples a sender with a different bit period. GPIO events can cause noise and framing errors. No analog noise or clock jitter |

Some instances lack modes, as on the chip: LPUART has no receiver timeout, auto baud
rate, LIN, synchronous mode, IrDA or smartcard mode, and UART4, UART5, UART7 and UART8 of
the H743 and H753 have no clock output or smartcard mode. Reserved word lengths, an
invalid `PRESC`, and `BRR` bit 3 with `OVER8` set halt the emulator.

LPUART schedules samples from the falling edge using the full BRR/256 divisor.
The VCD GPIO tracks and logic view use the board snapshots. Choose a sampling
interval shorter than the shortest pulse to see it. A terminal and the UART
track of a VCD show only the bytes. Rust tests can also use the USART directly.

| Method | Purpose |
|---|---|
| `push_timed_rx` | Send a byte with a given bit time, for auto baud rate |
| `push_break` | Hold the line low, for LIN |
| `push_rx_on_pin` | Send a byte to the selected RX pin, or to the TX pin in half-duplex mode |
| `observe_wire`, `take_wire_events` | Record drive, release, collisions, driver enable, clock and breaks |

USB needs a 48 MHz clock from the firmware and uses the embedded full-speed PHY. OTG_FS
is on PA11 and PA12 with AF10. On the F103, enabling CAN1 and USB together halts because
they share the packet memory.

The H743 and H753 have two FDCAN controllers with classical and CAN FD frames, the shared
message RAM, the clock calibration unit and, in FDCAN1, time-triggered CAN. The reference
manual leaves these points open:

| Point | mimop |
|---|---|
| Timing of message RAM accesses | Instant. The RAM access failure and watchdog interrupts do not occur |
| Byte and halfword writes to the message RAM | Write the value to all lanes of the word |
| Edge filter during bus integration | Accepted without effect, since the bus has no glitches |
| Reset values of TURCF and TURNA | 0x1000_0000 and 0x0001_0000, as in the Bosch user manual |
| Ethernet PPS and PTP as the source of time-triggered events | No events, because the Ethernet MAC has no PTP yet |

### ADC and DAC

<!-- support:begin stm32-analog -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Regular sequences, timer and EXTI triggers, DMA | ✅ | ✅ | ✅ | ✅ | ✅ |
| Injected conversions | · | ✅ | ✅ | ✅ | ✅ |
| Analog watchdog | ✅ | ✅ | ✅ | ✅ | ✅ |
| Discontinuous mode | ✅ | ✅ | ✅ | ✅ | ✅ |
| Oversampling | ✅ | · | · | ✅ | ✅ |
| Differential inputs | · | · | · | ✅ | ✅ |
| Dual mode | · | ✅ | · / ✅ | ✅ | ✅ |
| DAC | ✅ | · | · / ✅ | ✅ | ✅ |
<!-- support:end -->

Conversions take as long as in the reference manuals and have no noise or error.
Set input voltages on the analog pins with input files, scenarios or the web UI.

| Chip | Behaviour |
|---|---|
| F103, F411 and F446 | Changing a sequence register while its group converts halts, where the chip restarts the conversion |
| F446 | The common DMA buffer holds three results. A fourth halts |
| L476 | `VREF+` is bonded to `VDDA` in this package, where the datasheet requires VREFBUF to stay off. Enabling it halts |
| H743 and H753 | Without DMA, the end-of-sequence flag appears only when the last result reaches the data register, as on the chip. Read the register after each conversion |
| H743 and H753 | If a differential input leaves its negative channel out of `PCSEL`, `mimop` warns and takes that side as 0 V. ST's HAL does this on ADC3, and Zephyr on every ADC. The [board notes](../board/nucleo-h743zi2/README.md#analog-inputs) list the channel numbers |

**DAC.** Each channel supports software, timer and EXTI triggers, DMA, noise and triangle
waves. The G071, L476, H743 and H753 add the output buffer with its trimming registers and
sample-and-hold. The voltage follows the data register without settling time, loading or
buffer errors. A connected DAC takes priority over an external input on the same pad. The
manuals leave a trigger during a pending conversion open: `mimop` halts.

**Operational amplifiers on the L476, H743 and H753.** The output drives its pad and the
internal ADC inputs. Calibration works as in the reference manual: `CALOUT` changes at trim code
16, which is also the factory code. ST publishes neither the factory code nor the offset per
step, so the trim codes do not move the output. Without internal feedback the output is 3.3 V or
0 V, whichever the two input pins select. Set the voltage of the negative input to that of the
positive input for an external network that closes the loop: the output then rests at 1.65 V.

### Flash on the STM32

<!-- support:begin stm32-flash -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Programming and erasing | ✅ | ✅ | ✅ | ✅ | ✅ |
| Fast row programming | 🟡 | · | · | 🟡 | · |
| Write protection | ✅ | ✅ | ✅ | ✅ | ✅ |
| Option programming and reload | ✅ | ✅ | ✅ | ✅ | ✅ |
| Read protection and debug access | 🟡 | 🟡 | 🟡 | 🟡 | 🟡 |
| Watchdog, reset and boot options | 🟡 | ✅ | ✅ | 🟡 | 🟡 |
| PCROP | ✅ | · | ✅ | ✅ | 🟡 |
| Secure-only regions | · | · | · | · | 🟡 |
| ECC error reporting | ✅ | · | · | ✅ | ✅ |
| Bank swap | · | · | · | ✅ | ✅ |
| Flash CRC | · | · | · | · | 🟡 |
<!-- support:end -->

| | Programs | Erases |
|---|---|---|
| F103C8 | halfwords | 1 KiB pages |
| F411RE, F446RE | bytes, halfwords or words | sectors |
| G071RB, L476RG | aligned double words or 256-byte rows | 2 KiB pages |
| H743, H753 | 256-bit flash words | sectors in both banks |

Instructions and CPU data reads wait for a busy bank. Code in SRAM or another
bank can keep running. A second programming store can set a sequence error.
The H7 has a queue and stalls when it fills. DMA streams and MDMA program H7 flash
through the same queue. A stream waits on a busy source bank. MDMA halts on a
busy bank or an ECC fault. The H7 model treats a second, different write to a
programmed word as a double ECC error. Silicon may produce a different result.

**Option bytes.** On F103, unlock KEYR and OPTKEYR, erase with OPTER and
program halfwords at `0x1fff_f800` with OPTPG. The controller supplies the
complement. Reset loads OBR and WRPR. Each WRP bit covers four pages.
On F4, unlock OPTCR and set OPTSTRT. Reset applies the programmed sector
mask. SPRMOD changes the mask to active-high execute-only protection.
G071 and L476 take the two OPTKEYR keys after the main unlock. Set OPTSTRT,
wait for completion, then set OBL_LAUNCH to reset and load the options.
A pin reset alone leaves the active options unchanged on these two devices.

Write protection blocks programming and erasure and sets WRPRTERR or WRPERR.
A data read of execute-only code sets RDERR or H7 RDPERR. RDP blocks debugger
access to main flash. Returning to level 0 erases user flash, subject to
PCROP and H7 secure-area retention. Level 2, where available, disables debug
access and cannot be reversed by firmware or reset. Saved states include
the programmed options and operations in progress. This models firmware
behavior only. Host image loading and state files remain accessible.

The models apply hardware watchdog start and low-power entry reset options.
L476 also clears SRAM2 on reset when SRAM2_RST is clear.
BOOT pins default low. G071 can select the SRAM vector table and halts on
system ROM boot. L476RG has two fixed banks. DUALBANK applies only to smaller
parts (RM0351 §3.7.8). BFB2 selects the second image directly and FB_MODE
exchanges both aliases. H7 loads BOOT_ADD0 and applies SWAP_BANK_OPT on
reset, including the bank-specific register windows (RM0433 Table 20).
The models omit the ROM bootloader, its fallback checks, analog brownout
thresholds, debug attachment history and RDP restrictions on code booted
outside flash. H7 models nonsecure access restrictions and warns on SECURITY.
Use `bus.provision_secure_area(bank, scar)` at tick zero to supply a secure-only
range in physical bank 0 or 1. Nonsecure code can remove it with an authorized
bank erase. Protection removal takes effect when the bank erase starts.
The ST secure library and secure execution transitions are unavailable.

**Rows and ECC.** Run the writer at 8 MHz or faster. Erase the page or bank on
G071, or the bank on L476, then issue 64 consecutive word stores with FSTPG.
The model commits the row at completion. On error it keeps complete double
words already accepted. It omits concurrent reads at launch and analog voltage
ramping. `system.inject_flash_ecc(address, double)` on G071 and L476 reports
an error at a main flash byte address. The first failing double word stays
latched until software clears the flag. Single errors can request the flash
interrupt. Double errors pend NMI. Injection reports the event directly,
without corrupting storage or simulating cache-dependent repeat reads.
RM0444 §3.3.3 specifies three zero low address bits, while the ECCR
register description calls the field a double-word offset. G071 exposes
the low 16 bits of the aligned byte address, so the two 64 KiB halves alias.

**Timing.** The F103 uses 40 µs per halfword and 20 ms per erase.
F4 uses 16 µs per store and the parallelism-dependent erase times in
[F411 Table 45](https://www.st.com/resource/en/datasheet/stm32f411re.pdf#page=93)
and [F446 Table 48](https://www.st.com/resource/en/datasheet/stm32f446re.pdf#page=112).
[G071 §5.3.10](https://media.digikey.com/pdf/Data%20Sheets/ST%20Microelectronics%20PDFS/STM32G071_Rev1_DS.pdf#page=76)
and [L476 §6.3.10](https://www.stmcu.jp/wp/wp-content/uploads/2017/08/DS10198_Rev8.pdf#page=164)
give typical row times of 1.70 and 1.91 ms. H7 uses DS12110 Table 140.
Option programming has no separate calibrated timing in these models.
F4 uses a word interval, G0 and L4 use a page erase plus a programming
interval, and H7 retains its 100 ms estimate.

**H7 CRC.** Enable CRC_EN and select an address interval, sectors or a whole
bank. Both windows expose the same CRCDATAR. Burst rounding, word order and
the unloaded clock count follow [AN5507 Rev 3](https://www.st.com/resource/en/application_note/an5507-how-to-use-crc-to-check-the-integrity-of-the-internal-flash-memory-on-stm32h7-mcus-stmicroelectronics.pdf#page=7).
The model samples the data at launch and omits extra arbitration delays.
It halts on protected or faulty inputs and conflicting CRC requests.

### DMA, memory and other peripherals

<!-- support:begin stm32-other -->
| | G071 | F103 | F411 / F446 | L476 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| Circular and memory-to-memory DMA | ✅ | ✅ | ✅ | ✅ | ✅ |
| DMA streams, FIFO packing and bursts | · | · | 🟡 | · | 🟡 |
| DMAMUX | 🟡 | · | · | · | 🟡 |
| BDMA | · | · | · | · | 🟡 |
| MDMA | · | · | · | · | 🟡 |
| DMA2D (Chrom-ART) | · | · | · | · | 🟡 |
| QUADSPI | · | · | · / ❌ | ❌ | 🟡 |
| External memory (FMC) | · | · | · / ✅ | ✅ | 🟡 |
| SDIO, SDMMC | · | · | ❌ | ❌ | ❌ |
| RTC: calendar, alarms, wakeup timer, timestamps | ✅ | · | ✅ | ✅ | ✅ |
| RTC: counter with second, alarm and overflow interrupts | · | ✅ | · | · | · |
| RTC: tamper inputs | 🟡 | ✅ | 🟡 | 🟡 | ✅ |
| RTC: clock and calibration outputs, reference clock input | ❌ | ❌ | ❌ | ❌ | ❌ |
| RTC backup registers | ✅ | ✅ | ✅ | ✅ | ✅ |
| CRC unit | ✅ | ✅ | ✅ | ✅ | ✅ |
| RNG | · | · | · | ❌ | ✅ |
| RAMECC | · | · | · | · | 🟡 |
| HASH and CRYP (H753 only) | · | · | · | · | ✅ |
| Comparators | ✅ | · | · | ✅ | ✅ |
| USB PD | ❌ | · | · | · | · |
| Operational amplifiers | · | · | · | ✅ | ✅ |
| Voltage reference buffer (VREFBUF) | ✅ | · | · | ✅ | ✅ |
| DFSDM | · | · | · | ✅ | ✅ |
| SAI | · | · | · / 🟡 | 🟡 | 🟡 |
| SPDIFRX, camera interface (DCMI) | · | · | · / 🟡 | · | 🟡 |
| HDMI-CEC | ❌ | · | · / ❌ | · | ❌ |
| FMPI2C | · | · | · / ❌ | · | · |
| LCD-TFT and JPEG codec | · | · | · | · | ❌ |
| Segment LCD, touch sensing (TSC), firewall | · | · | · | ❌ | · |
| SWPMI | · | · | · | ❌ | ❌ |
| MDIOS, hardware semaphores (HSEM), clock recovery (CRS) | · | · | · | · | ❌ |
| Supply supervision (PVD, brown-out reset) | 🟡 | ❌ | ❌ | 🟡 | 🟡 |
| Trace (ITM, ETM, TPIU) | · | ❌ | ❌ | ❌ | ❌ |
<!-- support:end -->

In a column for two MCUs, `· / ❌` means that only the F446 has the peripheral.
The PVD compares the voltage from `set_vdd_mv` in the Rust API, or the PVD_IN pad
on L476 and the H7 (`set_pvd_in_mv`). A low voltage does not reset the chip. The PVD of F103,
F411 and F446 and the analog voltage detector (AVD) of the H7 are not emulated.

**DMA streams.** The F4 and H7 share a 16-byte FIFO per stream, priority arbitration,
packing in both directions, double buffering and flushing on disable. Direct transmit
preloads one item. Peripheral flow control starts at 65535. A final single or burst
request through `dma_last_request` flushes the stream. SDIO cannot supply that
signal yet. The bus grants requests immediately, so contention errors such as
`DMEIF` and the timing of H7 bufferable writes are missing. F446 ADC2 and ADC3
can send independent requests to DMA2. ADC multimode is unavailable.

**DMAMUX.** Synchronization and request generators count acknowledgements, chain
events and report overruns. EXTI, low-power timers and G071 TIM14 can drive
requests. Some D3 wake and interrupt sources need explicit input through
`dmamux_edge`. Configuration writes take effect immediately.

**H743 and H753.** BDMA can use SRAM4 and backup SRAM with D3 running alone.
MDMA can follow a circular list one hardware request at a time.
Requesting the entire circular list at once halts. DMA completion, QUADSPI and
DMA2D can trigger MDMA. LTDC, JPEG and SDMMC are absent. DMA2D supports
copying, filling, conversion, CLUTs, blending and YCbCr. It advances a pixel,
a pair of packed 4-bit pixels or a palette entry per virtual tick plus programmed
dead time. Bus contention and exact AXI timing are missing.

**Memory on the H743 and H753.** QUADSPI supports indirect transfers and mapped
SDR reads through the wired NOR device. Mapped reads issue one transaction per
access. Prefetch, access latency and continuous read mode are missing.

The FMC reaches [attached SRAM, NOR, NAND and SDRAM](connecting.md#components) from the CPU
and from DMA, runs code from them and takes the programmed bank timings. NAND covers ECC and
the ready interrupt, SDRAM the commands and the refresh errors. Contention between transfers
and extensions by `NWAIT` are missing.

The caches hold no data of their own by default, so a missing cache flush before a DMA
transfer goes unnoticed. `bus.enable_exact_cache()` in the Rust API makes them hold data, and
the firmware then reads stale memory as on the chip. Speculative fills and cache latency are
missing.

**FMC on the F446 and L476.** The registers, clock gate and reset are present. The LQFP64
package has no pins for an external memory, so none can be attached.

**RTC.** The clock follows virtual time and runs from the LSE, the LSI or the HSE. In Stop
and Standby, use the LSE or LSI. After a system reset, wait for `RSF` or set `BYPSHAD`
before reading the calendar. The backup registers survive a system reset.

| | Tamper inputs | Missing |
|---|---|---|
| G071 | PC13, PA0 | Internal tampers |
| F103 | PC13 | |
| F411 | PC13 | Alternate pins |
| F446 | PC13, PA0 | Alternate pins |
| L476 | PC13, PA0 | TAMP3 |
| H743, H753 | PC13, PC1, and PI8 where the package has it | |

A tamper clears the backup registers unless the firmware disables that. On the H743 and
H753 it also blocks the 4 KiB of backup SRAM, until the firmware writes a zero word there.
Changes of supply, voltage and temperature do not count as tampers.

**RAMECC on the H743 and H753.** The monitors of the three domains share IRQ 145. RAM
never fails on its own. Reported errors latch the flags and can capture the address and
data. `inject_ram_fault(address, data, check)` in the Rust API flips stored data and check
bits: a read corrects one wrong bit and reports two. ST does not publish the check matrix, so
the syndrome in `FECR` can differ from the chip. The trace RAM is missing.

The LSE of the F103 is ready at once.

## ATmega328P

### Packages and revisions

The socketed UNO R3 uses PDIP28 and the Nano VQFN32. The SoC registry also accepts
TQFP32 and VQFN28 (DS40002061B, ordering information, p. 635). The 32-pin packages
have two more ADC inputs, ADC6 and ADC7.
Revisions A, B and D are selectable. D is the default. C was never released.

See [ATmega328P errata](#atmega328p-errata) for the differences.

Arduino sketches built with PlatformIO run unmodified.

<!-- support:begin atmega328p -->
| | Support | Details |
|---|:-:|---|
| avr-gdb, flash load and data spaces, Z2/Z3/Z4 on instruction data accesses | ✅ | |
| debugWIRE | ✅ | DWEN with unprogrammed lock bits takes over RESET. BREAK halts execution in this mode (§25.4). Section 25 omits the wire command encoding and sleep clock list. mimop has no wire transport and retains normal sleep clocks. |
| Timer0, Timer1 and Timer2 in normal and CTC modes, Timer1 capture or ICR1 TOP | ✅ | |
| Fast, phase correct and phase and frequency correct PWM, compare outputs and external T0/T1 clocks | ✅ | |
| Timer2 from a watch crystal or external clock (`ASSR`) | ✅ | |
| UART, SPI | ✅ | |
| TWI (I2C) 7-bit master and slave transmit and receive, general call writes, address masking, interrupts and clock stretching, wake on address match | ✅ | |
| Electrical bus arbitration | ✅ | |
| ADC: single conversions, free running mode | ✅ | |
| ADC: all seven interrupt flag triggers | ✅ | |
| Analog comparator, external interrupts, watchdog | ✅ | |
| EEPROM | ✅ | |
| Flash writing with SPM, lock bits, boot fuses | ✅ | mimop halts on duplicate buffer loads, reserved signature reads or blocked RWW accesses. Section 27 gives no result for these cases. |
| Clock fuses | ✅ | CLKPR takes effect at the write boundary. The ripple counter phase is unspecified. |
| `SLEEP`, SMCR, BODS and PRR | ✅ | |
<!-- support:end -->

### AVR timers and PWM

Set the DDR bit to drive a compare output. Disconnecting OC restores the
PORT latch. The UNO LED on D13 is separate from the six PWM pins.

| Timer | OCnA | OCnB | External counter input |
|---|---|---|---|
| 0 | D6 (PD6) | D5 (PD5) | D4 (PD4) |
| 1 | D9 (PB1) | D10 (PB2) | D5 (PD5) |
| 2 | D11 (PB3) | D3 (PD3) | See ASSR below |

T0 and T1 sample the pad every I/O cycle, including D5 driven by OC0B.
Allow three cycles for synchronization. Keep each half-period longer
than one cycle and the clock below half the I/O frequency. Faster edges
can alias. The model does not simulate metastability. GTCCR can reset
the shared Timer0/1 divider (PSRSYNC) and Timer2 divider (PSRASY).
Set TSM with the selected reset bits to hold them until release.

### AVR ADC and Timer2

With ADATE set, ADTS 1–7 select ACI, INTF0, OCF0A, TOV0, OCF1B, TOV1
or ICF1. Only a rising flag starts a conversion. Clear the flag between
samples even if its interrupt is masked. After three CPU synchronization
cycles the ADC samples at two ADC clocks and finishes at 13.5. Timer1
capture accepts ICP1 (PB0) or the comparator output via ACIC.

The UNO uses the TOSC pins for its 16 MHz clock. To simulate a modified board
with a separate Timer2 clock, choose one source before running the firmware.

| Source | CLI | `[[boards]]` in mimop.toml | Rust on Atmega328pSystem |
|---|---|---|---|
| 32,768 Hz crystal | `--timer2-clock crystal` | `timer2_clock = "crystal"` | `soc.timer2.connect_crystal()` |
| External signal, e.g. 1 MHz | `--timer2-clock 1000000` | `timer2_clock = "1000000"` | `soc.timer2.connect_external_clock(1_000_000)?` |

Set EXCLK before AS2 for an external signal. Its frequency must be below
4 MHz. Without the selected source the emulator warns and Timer2 stops.
Each buffered write takes two rising TOSC1 edges. A second write to the
same busy register warns and is discarded. Hardware can corrupt the value.
After Power-save, TCNT2 reads the pre-sleep count until the next TOSC1
edge. Wait for an update to finish before going back to sleep to avoid
a repeated wake. The model assumes a stable source and keeps register
values when switching clocks or restarting the oscillator. Compare outputs
change in the timer clock domain. Interrupt flags cross to the CPU after
one timer cycle and three processor cycles.

### AVR sleep

`SLEEP` takes one cycle. With SMCR.SE clear, execution continues immediately.
With SE set, reserved mode codes 4 and 5 halt the emulator.

| Mode | Enabled interrupts that wake the CPU | UNO start-up cycles |
|---|---|---:|
| Idle | All modeled sources, including INT0/INT1 edges, comparator, SPI, USART RX and all timers | 0 |
| ADC Noise Reduction | Common sources below, asynchronous Timer2, ADC completion and EEPROM/SPM ready | 0 |
| Power-down | Common sources | 16,384 |
| Power-save | Common sources and Timer2 compare or overflow | 16,384 |
| Standby | Common sources | 6 |
| Extended Standby | Common sources and Timer2 compare or overflow | 6 |

All modes accept pin changes (PCINT), **low levels** on INT0/INT1, TWI slave
address matches and watchdog interrupts. On the ATmega328P, INT0/INT1 edge
detection requires the I/O clock and wakes only Idle. External and watchdog
resets restart at the reset vector. An external wait advances virtual time
through the requested timeout and reports `DORMANT waiting for external input`.

Idle and ADC Noise Reduction start an enabled, idle ADC. PRR freezes the
selected peripheral clocks. Power-save and Extended Standby also support
synchronous Timer2.

The table uses the UNO low fuse 0xFF. Add four halted cycles, then four for
interrupt entry if SREG.I is set. The handler runs before the instruction
following `SLEEP`. With I clear, execution resumes there without an ISR.
A timed MCUCR.BODS/BODSE sequence adds about 60 µs in the four deepest modes
when BOD is enabled. BODLEVEL selects 4.3, 2.7 or 1.8 V or disables detection.
The supply stays at 5 V. Standby and Extended Standby require the resonator.
Power-down and Power-save use the oscillator start-up counts in DS40002061B
Tables 9-4, 9-6, 9-12 and 9-14. Internal RC sources take six oscillator cycles.

### TWI

[Host transfers and components](connecting.md#i2c-targets) use bus 0 on the UNO.
The master clock follows `TWBR` and `TWPS`. Each address or data byte takes nine
clocks including ACK. START, repeated START and STOP each take one clock.
A pending `TWINT` pauses the next phase until firmware clears the flag.
The model works at byte boundaries. It has no pin waveforms, rise times or
shorts. Submit `I2cTransfer` requests at the same tick as each other or the
firmware START to compete. Later host requests return a busy error. The first
differing address, direction, data or reader ACK bit decides the winner. Zero
wins. Losing hosts return their partial results. AVR loss gives `0x38` or, if
the winning address selects the AVR, `0x68`, `0x78` or `0xB0`. The clock
model uses symmetric periods rounded to CPU cycles during contention.
Conflicting STOP, repeated START and data phases warn and abort the transfer.

### Flash writing

SPM erases and writes 128-byte pages, and each operation takes 4.5 ms. Flash bytes that
were not loaded read as `0xFF`. The oscillator calibration byte is always `0x80`.

SPM in the application section has no effect. The emulator halts on a duplicate word load, a reserved
signature address, and a read or fetch from the blocked RWW section.

### Fuses and the boot section

The UNO starts sketches at address zero because mimop ships without a bootloader. A real
UNO starts in the 512-byte boot section at byte address `0x7E00`. To do the same, supply
an image that includes code there and change the high fuse:

```bash
mimop run combined.hex --board arduino-uno --hfuse 0xDE
```

| Option | Default |
|---|---|
| `--hfuse` | `0xDF` (BOOTRST=1) |
| `--lfuse` | `0xFF` |
| `--efuse` | `0xFD` |
| `--lock-bits` | `0xFF` |

Pass the actual bytes, with zero for a programmed bit. BOOTSZ, BOOTRST and the boot lock
bits control execution and access, and software can read the bytes with LPM.
Restoring a state restores its fuses.

The UNO has a 16 MHz resonator. Use `--lfuse 0xE2` for 8 MHz internal RC,
`0x62` for the same source divided by eight or `0xE3` for 128 kHz. Missing
sources, incompatible resonator ranges and reserved settings halt execution.
CKDIV8 sets the initial divider. Write 0x80 to CLKPR, then write CLKPS within
four CPU cycles. The divider changes at the write boundary. Hardware produces
two active edges during the switch, which takes one old period plus one to two new
periods. The datasheet leaves the exact ripple counter phase open. CKOUT drives PB0 (D8) even during reset.
With CKOUT enabled the board counts two ticks per CPU cycle to capture both
edges in VCD. The SoC always counts CPU cycles.

Firmware loading starts at reset release. External and watchdog resets hold
execution for oscillator start-up plus 14 oscillator cycles and the selected
5 V delay (65 ms on the default UNO). EEPROM programming takes 3.4 ms for an
atomic write or 1.8 ms for either half. Independent deadlines round up to a
CPU cycle when the divider changes.

## CH32X035

CH32X035 DS V2.3 and RM V2.0 list no silicon revisions, revision-specific
limits or errata. RM §19 identifies flash capacity and the unique device ID.
The generic QingKe version field gives no CH32X035 revision mapping.
The CLI rejects `--revision` and `--errata` for this board.

<!-- support:begin ch32x035 -->
| | Support | Details |
|---|:-:|---|
| GDB | ✅ | CPU data watchpoints include XW, LR, SC and read-modify-write atomics |
| probe-rs | ✅ | Virtual JTAG probe through BMP with probe-rs 0.32. The WCH-Link protocol is not emulated |
| QingKe V4C core with RV32IMAC and the eight XW instructions, interrupts (PFIC, EXTI), SysTick | ✅ | |
| GPIO | ✅ | |
| TIM1, TIM2, TIM3 | ✅ | RM §12.4.3 leaves MSM latency, feedback ordering and divided ETR duty open. mimop uses one HCLK, simultaneous sampling and 50% duty |
| USART1–4 | ✅ | Includes LIN sync break generation and SIR pulse timing (RM §14) |
| SPI1 | ✅ | LSBFIRST CRC reflection convention has no example in RM §16.2.5. SCK follows host or master timing, MOSI follows master CPHA |
| I2C1 | ✅ | RM §15.9 leaves ARP and alert state transitions open. ENARP accepts 0x61, firmware handles commands, SMBALERT uses STATR1 bit 15 |
| ADC1 | ✅ | RM §10.3.15 leaves the scan mapping open. mimop matches windows 0–3 to input numbers 0–3 |
| DMA1 | ✅ | PINC follows PSIZE through ADC_WDTR3 and addresses byte lanes of USART, SPI and I2C registers |
| Watchdogs (IWDG, WWDG) | ✅ | |
| Sleep, Stop and Standby | ✅ | RM §§2.4, 4 leave flash access during software sleep and AWU restart phase open. mimop keeps reads available and restarts both counters |
| Flash writing | ✅ | MER and BER32 timing absent from DS table 3-11. Both use 2.5 ms. PC3 reset is edge-triggered |
| USBFS device, CDC ACM | ✅ | EP1–3 use the data toggle to select the DMA bank. Host traffic resumes a suspended device at the first SOF or token |
| USB host | ✅ | DMA for control, bulk, interrupt and isochronous transfers, SOF, low-speed PRE through a full-speed hub, forced SE0/J/K. Packet times do not include stuffed bits |
| Programmable protocol I/O (PIOC) | ✅ | The WCH manuals leave codec rounding and the first Manchester polarity open. mimop moves a fractional edge to the next HCLK. A Manchester zero stays low and a one goes high, then low |
| Touch key detection (TKEY) | ✅ | RM §§11.1 and 11.3.3 disagree on the charge offset clock. mimop uses system clocks and accepts measured voltages because the capacitance curve is absent |
| Operational amplifiers and comparators | ✅ | External feedback networks must supply the negative input. RM §17 omits high thresholds and hysteresis width. The model uses half-supply and a configurable band |
| USB PD | ✅ | RM §21 does not specify filter width or wake qualification. mimop uses two HCLK cycles and the selected comparator edge |
<!-- support:end -->

TIM1 and TIM2 support down-counting, centre-aligned counting and repetition. All
three timers support one-pulse mode. TIM3 follows RM §13.4.1, which reserves DIR and
CMS despite the counting modes listed in the chapter overview. TIM1 and TIM2 can
trigger one another through ITR0 and ITR1. TRGO supports reset, enable, update, CC1
pulses and PWM reference levels. TI1 and TI2 can reset, gate, start or clock the
counter. TIM1 and TIM2 also accept quadrature input and prescaled ETR clocks. Direct
capture and ETR inputs use the configured sample rate and stable sample count. ETR
inversion follows §12.2.2.3 despite the RO label on ETP in §12.4.3. The duty
cycle of divided ETR is unspecified. The gate opens at the first divider rollover and closes half a period later.
RM §12.4.3 gives no cycle count for the MSM delay. It also leaves the order
of simultaneous feedback triggers open. MSM and circular routes latch triggers for one HCLK. TIM1 and TIM2 drive
complementary PWM with dead time, BKIN, automatic recovery and register locks.
COMG or rising TRGI can latch output controls and request DMA. Inject a
single CSS break event with `System::clock_failure` (RM §12.3.8). The
transition to the idle level on break is immediate. Update, compare, capture and
trigger events can request DMA transfers for timer registers, GPIO, memory or mapped
serial and ADC data registers. TIM1 and TIM2 DMAADR bursts use DBL + 1 halfword
transfers starting at register index DBA. The RM does not state the DBA unit
explicitly. The model uses the four-byte register spacing. TIM3 has no PD2 pad for the ETR route in the RM.

USART1–4 support CTS/RTS, break, mute, synchronous CK, single-wire half duplex and
all four stop lengths. Half cycles round up to an HCLK boundary. The board UART
metadata reports whole stop bits rounded up. LBCL follows RM §14.10.5 (1 suppresses
the last clock pulse). Smart-card mode uses TX for both directions, supports parity
NACK, delays TC by GT and divides CK by twice PSC. IrDA models the NRZ interface
to the SIR transceiver with opposite TX and RX polarities. Low-power mode accepts
the eight-bit prescaler and holds new transfers at zero. A zero produces a pulse
of 3/16 bit in normal mode or three divided clock periods in low-power mode,
bounded by the bit slot. RX latches an active-low pulse through the vote.
LIN uses the minimum 13 dominant bits. RM §14 does not specify the exact
break extension, optical glitch rejection or noise vote positions. The model
uses three samples spaced 1/16 bit apart around the center. In half duplex
they see the resolved TX pad, including any peer pulling the wire low.

SPI1 drives master SCK and MOSI on the remapped pads and supplies SCK during host transfers. SPI1 accepts 8- and 16-bit host transfers on bus 1, with hardware NSS or software
selection. Master hardware NSS follows SPE with SSOE enabled. Single-wire
slave transfers obey BIDIOE. Full-duplex CRC uses separate zero-reset
accumulators, wire-order input and the programmed polynomial. RM §16.2.5
gives no LSBFIRST checksum example to verify the reflection convention.

I2C1 uses the shared host master on bus 1. During a master address or write,
`i2c_contend` supplies a competing byte. A dominant zero wins at the first
different bit. After arbitration loss, call `i2c_peer_stop` to clear BUSY.
RM §15.9.1 names ENARP without specifying the address or protocol state
transitions. §15.9.2 mentions SMBALERT but the status bits are reserved.
With ENARP enabled the slave acknowledges address 0x61. Firmware supplies the ARP responses. `smbus_alert(true)` latches STATR1 bit 15 on assertion and uses the error IRQ. `i2c_peer_clock` takes low and high durations in HCLK cycles between bytes. SCL combines the longer low phase with the shorter high phase. For a 10-bit address, use the 7-bit
header `0x78 | (address >> 8)` and put the low address byte first in the write
buffer. Set `restart` for a subsequent read. A wired component receives that same
byte sequence and must recognize the low address byte. The slave supports a second
address, general call, clock stretching and PEC. POS selects the second byte for a
two-byte PEC receive.

ADC1 scans up to 16 regular and four injected ranks. It supports continuous,
discontinuous and automatic injected conversions, timer and EXTI triggers, signed
offsets, four watchdog windows with a shared interrupt and independent resets, and regular DMA. VREFINT uses the typical
1.2 V value. The register encoding for DISCNUM takes precedence over the conflicting
examples in RM §10.2.4. RM §§10.3.15–18 define three more window registers
but do not say how AWD_SCAN associates them with ADC channels or sequence
ranks. With AWD_SCAN set, input numbers 0–3 select their matching windows. Higher inputs are unmonitored. With scanning off, window 0 applies to all selected inputs.

OPA1 and OPA2 support internal PGA gains of 4, 8, 16 and 32 with ideal
clipping at the ADC reference. Read `opa_output_mv` or sample the selected
ADC pad. CMP1–3 compare inputs set by `set_adc_mv` or `set_analog_pin_mv`
and drive GPIO or TIM2. The model switches immediately and uses a strict
greater-than comparison. With HYEN, `set_cmp_hysteresis_mv` supplies the half-width of the retention band (default zero). With external feedback the caller supplies both input voltages. The model saturates to a rail or uses 16× gain relative to PA1 in NSEL=2. Polling samples each positive terminal at the configured interval. Outputs at or above 1650 mV qualify for polling, reset and active-high timer break.

TKEY uses the first regular rank. Write CHGOFFSET and ACT_DCG, then read
RDATAR after EOC. The model samples the voltage supplied through `set_adc_mv`
at the end of charging. Alternatively, supply an electrode response with
`set_touch_samples(channel, &[(discharge_clocks, charge_clocks, mv)])`.
Both durations use system clocks. The table selects an exact measurement at
startup and rejects missing timings. An empty table restores the ADC input.
RM §11 gives no electrode capacitance curve. Discharge
and TKCG use ADC clocks. CHGOFFSET uses system clocks per §11.3.3, although
§11.1 describes the sum in ADC clocks.

DMA1 supports memory copies from flash or SRAM to SRAM. Source and destination
widths are independent (8, 16 or 32 bits). Higher priority wins, then the lower
channel number.

PIOC follows WCH’s [PIOC and CHRISC8B manuals](https://github.com/openwch/ch32x035/tree/af1c85f9dada11d71ceaa8866b8874399567e97e/EVT/EXAM/PIOC/Tool_Manual/Manual).
The clock gate assigns the last 4 KiB of SRAM to the eMCU. Execution
starts at word 1. Taken transfers and RDCODE take two clocks. This chip
uses the BCTC encoding in place of WRCODE and has one program space.
Nonzero RCODE selectors and CLRWDT halt with diagnostics. Only Timer0
can reset a stalled WAITB. The six stack entries hold 11 bits each.

Host byte, halfword and word writes take priority on the same clock.
Reading CTRL_RD clears the unread flag and a dummy write acknowledges
IRQ47. The §5 legend identifies the host X/Y bits in TIMER_CTRL[5:4]
(X in bit 4), although the table places the S marks on TMR0_COUNT.
IO0 uses PC18 or PC7 and IO1 uses PC19. Enabled pin changes wake SLEEP
and all SLEEPX modes and request IRQ47. Restarting the gate also wakes
the core. Timer0 can drive IO0 with a divided clock or PWM.

SB_PORT_IN_EDGE selects the previous edge or the current sample at HCLK
resolution. The codec latches the next TX bit on wrap. The decoded bit is
ready in the final quarter. The model compares initial and midpoint levels
for Manchester and reads PWM at midpoint. Manchester zero stays low and
one goes high then low. Fractional PWM transitions use the first HCLK
at or after the threshold. WCH specifies the duty fractions and transition
count, leaving rounding and starting polarity open.

Set `MIMOP_PIOC_EXAMPLES` to the directory containing `EVT/EXAM/PIOC`
to run the external BIN tests for WS2812, DS1820, NEC, I²C, UART and
single wire with `cargo test -p mimop-ch32x035 --lib pioc::examples`.

USB PD CC1 and CC2 use the six thresholds in RM §§21.2.15–16. Supply the
resolved voltage with `set_cc_mv` and read the selected pull-up and drive
mode with `cc_pullup_ua` and `cc_low_voltage_drive`. The comparator input
reads its reset value when disabled. The RM does not specify its value at
exactly the threshold. The model treats equality as high.

`take_pd_bmc` and `receive_pd_bmc` exchange two line levels per bit, from
preamble through EOP or reset. Ordered sets follow [AN1974](https://ww1.microchip.com/downloads/aemDocuments/documents/OTH/ApplicationNotes/ApplicationNotes/00001974A.pdf#page=3).
TX_SEL follows RM §21.2.7 (0x50 and 0x44 for SOP′ and SOP″), which differs
from ch32-hal's 0x05 and 0x11. The model follows ch32-hal for the clock
divider (counter plus one) and RX DMA count (includes CRC). TX snapshots
SRAM on start. RX validates the whole frame before scheduling SOP, byte
and completion events on IRQ49. Hard and cable reset follow RM §3.1.
RM §21 does not specify the filter width, when IF_RX_BIT reports one
versus five bits, or wake input qualification. IF_RX_BIT is set on each decoded bit, including the preamble. RX_STATE and the nibble indicator follow symbol progress. PD_FILT_EN delays comparator updates by two stable HCLK cycles. IE_PD_IO routes a transition to WAKE_POLAR on the selected comparator to EXTI29. The BMC API takes decoded half-bit levels and cannot represent shorter glitches.

To attach a device to the host port, see [USB devices](connecting.md#usb-devices).
The chip uses its internal full-speed PHY. RM §18.2.3.9 mentions `bUH_TX_BUS_RESUME`, which
sends a 30 ms wake-up signal, but no register of the manual contains this bit. Firmware can
drive the wake-up signal (K) with `BASE_CTRL`.

In USBFS host mode, use `System::set_usb_peer` with
`Some(mimop::usb::link::Peer::keyboard())`, `Some(Peer::cdc())`,
`Some(Peer::isochronous())`, or `None` to unplug. Set PC16 and PC17 to
pull-down inputs and enable USB_IOEN (RM §8). Firmware can force SE0,
J or K via BASE_CTRL[5:4] and read the line levels in HOST_CTRL.
`set_usb_peer_behind_hub(Peer::keyboard())` models an enabled downstream
port. The root sees full-speed idle and SOF. Select low speed and set
UH_PRE_PID_EN for downstream transactions. Direct low-speed ports use
keep-alives. With `Peer::hub`, power and reset each port before addressing its child.

Use `usb_peer_mut` to enqueue keyboard reports on EP1 or packets on EP2
and to collect EP2 output. The streaming peer uses 64-byte banks with
UH_R_RES and UH_T_RES for unacknowledged IN and OUT. The link schedules
nominal packet times without bit stuffing. A missing response yields PID
zero. Use `usb_host_fifo_overflow` during IN to inject an overrun.

USBFS EP4 shares EP0 DMA storage. `System::usb_isochronous` accepts individual
full-speed IN and OUT transactions of up to 64 bytes. The caller supplies the
transfer type, which the endpoint control register does not encode. Use
`usb_suspend` to suspend or resume the device and `usb_wakeup_asserted` to observe
firmware forcing K during suspend. The CDC host does not time resume signalling. RM
tables 18-5 and 18-6 specify buffer selection for host mode only. §18.2
requires one direction per double-buffered device endpoint but does not
specify which bank to select on a retry. A retry retains the bank until the data toggle changes.

`System::set_pvd_mv` drives the PVD input alone (default 3300 mV). PLS selects
the DS table 3-4 thresholds with 20 mV hysteresis. PVD0 drives EXTI26.
Wake-up takes the typical DS table 3-10 interval, rounded to an HCLK boundary
(1 µs for Sleep and 10 µs for Stop or Standby). Sleep leaves peripheral clocks running.
Stop and Standby retain GPIO, registers and
SRAM while HCLK stops. EXTI can wake the hart. IWDG and AWU continue on HSI/1024.
LP_REG with LP=x1 asserts Flash_ack immediately. Clearing the request sets FWAKE_FLAG and raises IRQ18 if enabled. The RM gives no software wake latency.
AWU uses the HAL period (APR + 1 counts) from enable. RM §4 does not say whether disabling AWU preserves the prescaler
phase or the window counter. mimop restarts both, including APR=0 for a single count. EXTI27 accepts the rising edge
in RM §4.2 and the falling edge used by ch32-hal.

Flash supports 256-byte fast pages, 1 KiB sectors, first-block 32 KiB erase and
full user erase. DS table 3-11 gives no BER32 or MER duration. Both currently
use the existing page erase delay (2.5 ms). The eight option bytes
and their complements occupy 16 bytes at `0x1ffff800`. Reset reloads OBR and write
protection for each 2 KiB region. Clearing IWDGSW starts IWDG at reset. Protected mode blocks debugger flash reads and patches, protects the first 2 KiB and restricts programming from SRAM. Programming the unprotected option erases main memory before the next reset reloads OBR. RST_MODE=00 assigns PC3 to active-low reset on F7P6 only (DS alternate-function table note 2). A falling edge resets the hart and peripherals. The model does not hold the core stopped while reset remains low. Data option bytes
default to 0xff.

An ELF starts at its entry point. The 62 KiB of flash start at address 0 and also appear
at `0x08000000`. The 20 KiB of SRAM start at `0x20000000`.

Firmware for the factory TinyUF2 bootloader starts at `0x4000`. Load its ELF directly,
because the bootloader and UF2 files are not supported.

## nRF52840

<!-- support:begin nrf52840 -->
| | Support | Details |
|---|:-:|---|
| GPIO with SENSE, GPIOTE | ✅ | |
| EasyDMA | 🟡 | Each peripheral above and below transfers with its own EasyDMA. They do not compete for the bus |
| PPI between the emulated peripherals | ✅ | |
| RTC, TIMER | ✅ | |
| Clock, power, FICR and UICR | 🟡 | Set DEVICEID, DEVICEADDR and DEVICEADDRTYPE with `bus.set_identity`. Measured VDD and optional VDDH drive MAINREGSTATUS, SAADC and comparators. `bus.set_vddh_mv` derives VDD from REGOUT0. The Dongle supplies a fixed nominal 5000 mV to VDDH. USB supply variation, board voltage drop, analog load and regulator ramp behavior are absent. `bus.regulators()` reports active converters. |
| System OFF with reset, GPIO, LPCOMP, NFC and USB wake, selective RAM retention | ✅ | Section power gates CPU and EasyDMA accesses. DMA to an inaccessible section halts the emulator. Retention preserves the bytes. |
| GDB and LLDB | ✅ | GDB Z2, Z3 and Z4 share four DWT slots with firmware and MEM-AP. Use aligned power-of-two ranges. PC and CYCCNT matches set MATCHED and DFSR. DebugMonitor exception delivery is absent. |
| probe-rs | 🟡 | APPROTECT blocks MEM-AP. PALL 0x5A selects the hardware and software variant with DISABLE and FORCEPROTECT (nrf-pac SVD). CTRL-AP holds execution and blocks MEM-AP during ERASEALL. ERASEALLSTATUS uses the 169 ms NVMC interval because §4.8.2 specifies no separate duration. Trace support below |
| UART0, UARTE0/1 with paced RX and TX pin timing | ✅ | |
| SPI0–2, SPIM0–3 with EasyDMA and SPIM3 hardware CSN and DCX | ✅ | |
| SPIS0–2 with EasyDMA and semaphore | ✅ | |
| TWI0/1, TWIM0/1 with EasyDMA and clock stretching | ✅ | |
| TWIS0/1 with two addresses and clock stretching | ✅ | |
| SAADC | ✅ | Scans share the accumulator. BURST repeats each input. The sample timer requires one channel |
| PWM0–3 | ✅ | mimop halts on a MODE change while counting down or a PRESCALER change between ticks. Table 72 does not define how the phase transfers. |
| Flash writing (NVMC) | ✅ | Partial erase uses the 1.05 maximum time factor. Incomplete page bits, cache line size and replacement, and the outcome of a write with READYNEXT low are unspecified. Use `bus.direct_mapped_icache(line_bytes)` for saturating instruction counts with explicit placement (one lookup per instruction, no wait states). Profiling without geometry and busy erase writes halt |
| Watchdog | ✅ | |
| RNG | ✅ | |
| TEMP | ✅ | Defaults to 25 °C. Set −40 to 85 °C with `--temperature`, `BoardInput::set_temperature`, a `temperature` input event, or scenario `set_temperature` (Rust) or `setTemperature` (TypeScript). Values are rounded to 0.25 °C. |
| USBD with CDC ACM, isochronous transfers, suspend and remote wakeup | ✅ | |
| I2S master and slave | ✅ | |
| Radio | 🟡 | BLE and Nordic 1M/2M, partial-byte LENGTH and S1 up to eight bits each, progressive RX DMA at byte boundaries after the header, CRC, whitening, address filters, RSSI, bit counter, shortcuts and PPI. IEEE 802.15.4 with SFD, CRC, ED and CCA. BLE coded S=2 and S=8 require an intact access address and coding indicator. CCA reschedules early busy detection when frames arrive after CCASTART and accepts measured peaks via `bus.cca_peak`. `bus.configure_mhr_match(compare_ones, little_endian)` selects an explicit four-octet MHR comparison after a mask write. PS omits mask polarity, byte order, match timing and RF correlation amplitudes. Wider headers are unsupported. CCM snapshots encrypted TX at ADDRESS. TX samples the header at START and each payload byte at its first bit. |
| CCM and AAR | 🟡 | Standalone and PPI-driven TX encryption, RX decryption and address resolution. RATEOVERRIDE rescales standalone transfer time. KSGEN checks the entire scratch range. PS §6.4.9.17 gives its size but no layout. mimop stores the 16-byte MIC mask followed by 27 or MAXPACKETSIZE stream bytes at ENDKSGEN. CRYPT reads them from SRAM. Standalone CRYPT samples one payload byte per byte period after two header periods. The header becomes visible with the first byte and the MIC with the last. Radio RX still decrypts at PAYLOAD. Shared-bus arbitration remains unmodelled. |
| EGU0–5 | ✅ | |
| QDEC with debounce and LED output | ✅ | |
| COMP and LPCOMP | ✅ | |
| ECB with EasyDMA | ✅ | |
| QSPI | 🟡 | EasyDMA, XIP at `0x12000000`, erase, custom instructions and deep power-down. `bus.set_nor_timings` sets external page and erase times (default zero). WIP polling, 32-bit single, dual and quad page program and 32-bit erase. ENABLE acquires the selected pads. PSEL carries SCK, CSN and command, address and data phases. XIP charges one four-byte transfer per instruction and the operand width on loads. RXDELAY extends completion. Exact cache geometry, external sampling errors, page and WREN chip-select gaps, status polling waveforms and custom EN4B sequences remain open. |
| PDM | ✅ | Queue PCM frames with `bus.push_pdm_frame(falling, rising)` at default gain. ENABLE acquires CLK and DIN. Models clock division, ratio, gain and stereo or mono DMA. For raw DIN, set newest-first FIR taps with `bus.set_pdm_filter(&taps)`. CLK drives the selected pin. Samples use the 3.2 dB default gain and 5 ms filter delay (§6.15.8.1), with silence until the first result. Nordic gives no coefficients or transient values. The default PCM input bypasses the filter. |
| NFC-A | 🟡 | Rust reader via `bus.set_nfc_field`, `inject_nfc` and `take_nfc_frame`. Field wake, full UID cascade selection, CRC-A and EasyDMA. Partial-bit anticollision and 128-carrier WindowGrid. Parity and framing are implicit. The reader cannot inject parity or framing errors. Figure 65 shifts the frame timer by 20 or 84 carrier periods according to the final supplied bit. Missing STARTTX raises FRAMEDELAYTIMEOUT. |
| CryptoCell ENABLE and HOST_RGF | ✅ | Lifecycle, key selection, lock and key validity. Only the written-word mask is retained for KDR. |
| Access control lists (ACL) | ✅ | Eight write-once regions, two-cycle activation, flash access faults and debugger RAZ/WI. Any denial wins when regions overlap. The PS gives no priority. |
| Memory watch unit (MWU) | ✅ | CPU reads and writes, inclusive ranges, peripheral subregions, two-cycle events, PPI, IRQ and NMI. Debugger and EasyDMA accesses bypass the watch. |
| Power-fail comparator (POF) | ✅ | `bus.set_supply_mv(vdd, vddh)` drives thresholds, 50 mV hysteresis, POFWARN, PPI, IRQ and flash write inhibition. Sampling continues in sleep during HFXO, synthesized LFCLK, UART reception, radio listening, I2S, SAADC and timed HF transfers. The PS gives no complete request list. Other sleeping configurations use periodic sampling. |
| Trace (ITM, ETM) | 🟡 | TRACECONFIG selects SWO or parallel pins and divided TRACECLK. ITM stimulus and DWT FUNCTION=3 value packets use Arm DDI0553B.n F1.2.10 and F1.2.2. Select NRZ (SPPR=2) and formatter bypass. P1.00 in CLI `--vcd` sends 8N1 at trace port speed divided by ACPR+1. Read completed bytes with `bus.take_swo()`. The trace bus ID is stored but has no effect in bypass. Exception, sync and timestamp packets follow DDI0553B.n B13.1 and F1.2.6–16. Both timestamp clocks use virtual CPU ticks, with 28-bit local and 64-bit global counts. DEBUGCTRL gates ITM and FPB on reset. No formatter frames, asynchronous timestamps, Manchester, parallel data or ETM instruction stream. The local ARM text describes FFCR but lacks the CoreSight frame encoding and Cortex-M4 ETM protocol. |
| CryptoCell engines | 🟡 | CC_RNG accepts completed 192-bit samples via `bus.supply_cc310_entropy`, with EHR and host interrupts. nrf-pac 0.4.0 maps the engines. Synchronous memory DMA supports bypass, software-key AES-128 ECB and CBC in both directions, CTR, CBC-MAC, CMAC, SHA-1, SHA-224/256 and ChaCha20. CCM combines CTR and CBC-MAC. ChaCha20-Poly1305 combines key generation and mapped PKA arithmetic. PKA shifts support zero and one fill across word boundaries. The SVD does not specify the shift encoding. mimop uses the low five bits of operand B plus one. Neither is a single DMA command. The SVD does not explain all PKA address units (mimop uses word indices) or engine latency. CPU FIFO uses DIN_CPU_DATA and aligned final words for the supported flows. Chained flows hash AES output or the original input. Flow 10 writes the digest in standard byte order, which the SVD leaves open. RNG SRAM DMA uses byte offsets, transfers up to the system RAM size and reverses each word for big-endian access. The SVD gives no capacity, so unwritten bytes fault. Noise acquisition, ModMulN and full status flags are missing. Unsupported commands halt. |
<!-- support:end -->

For a deterministic radio link, call `board.soc_mut().bus.take_transmissions()` after TX starts.
Pass the resulting `mimop::air::Medium` to each peer with `bus.inject_air(batch.clone())`
before advancing it past the preamble. Timestamps and durations use 64 MHz ticks.
The sender supplies TXPOWER as the initial level. Set each packet’s level in dBm to model path loss.
Overlapping packets on the same frequency fail CRC. There is no automatic loopback.
Early export snapshots the unsampled tail for the peer. For final TX data, drain after PAYLOAD. CCM supplies a full encrypted packet at ADDRESS. RX writes the complete header, then each payload byte as it arrives.
BCMATCH exposes the bytes received so far to AAR. Device address checks run at PAYLOAD.
Stopping a transmission does not retract a packet already routed to another board.

Link an ELF for 1 MiB of flash at address 0 and 256 KiB of RAM at `0x20000000`, without
SoftDevice or a bootloader. On the nRF52840 Dongle, the factory MBR and USB DFU
bootloader are not included, and mimop starts the application directly. If no
flash segment is loaded at address 0 and the lowest flash segment starts at
`0x1000`, the Dongle uses the vector table at `0x1000`. Other nRF52840 boards
continue to use the vector table at address 0.

| | nRF52840 DK | XIAO nRF52840 |
|---|---|---|
| Terminal 0: UART0 or UARTE0 | TX P0.06, RX P0.08 | TX D6 (P1.11), RX D7 (P1.12) |
| Terminal 1: UARTE1 | any pins | any pins |
| QSPI flash | MX25R6435F (8 MiB) | P25Q16H (2 MiB) |

- **USB** uses the CDC host by default. For endpoint 8 use `System::usb_iso_in` and
  `usb_iso_out`. Supply the idle delay and K pulse duration to `usb_suspend`, observe
  `usb_wakeup_asserted`, and deliver the host response with `usb_resume`.
- **Terminals** follow the controller, even if the firmware connects it to other pins.
- **SPI and I2C components** use the number of the controller plus one: SPI3 is SPIM2. Their
  pins must match `PSEL`. Drive chip select and display control with GPIO or use
  SPIM3's CSN and DCX outputs.
- **[SPI and I2C targets](connecting.md#nrf52840-serial-wiring)** use zero-based bus
  numbers. Disable the current peripheral before changing the mode or pin assignments
  of a shared instance. SPI transfers use matching clock modes. SPI and I2C exchange
  whole bytes, so individual SCK and SCL edges and MISO sample delay are outside the model.
- **EasyDMA** array lists advance by MAXCNT per buffer. UARTE has neither LIST nor
  FRAMETIMEOUT on this chip. Paced input and TX follow the programmed frame format.
- **Analog inputs** AIN0 to AIN7 accept 0 to 3.3 V. Input bias applies to undriven pins.
- **RNG** returns the same bytes in every run, so that a run can be repeated.
- **Flash programming** stalls code in flash. Code in RAM can queue one more word during a write.
- **Timing** uses fixed oscillator startup times and a deterministic order for simultaneous events.

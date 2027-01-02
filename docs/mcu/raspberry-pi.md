# RP2040 and RP2350

The RP2040 and the RP2350 share most of their peripherals, so this page describes them
together. The pages of the [RP2040](rp2040.md) and the [RP2350](rp2350.md) list the state of
every function of one chip, its errata and its documents.

pico-sdk and embassy-rp firmware runs unmodified on the RP2040 and on the Cortex-M33
cores of the RP2350. On the [Hazard3 cores](rp2350.md#risc-v) of the RP2350, rp235x-hal
firmware does.

GDB sees both cores as threads, with the registers of both security states on the RP2350.
See [debugging](../debugging.md) for the separate probe-rs chip names.

Byte and halfword stores to IO registers drive the full word before XOR, SET or CLR. For example,
writing byte `0x3c` to PWM CC at offset 1 writes `0x3c3c3c3c`. On RP2350 the same store at offset
`0x4001` writes `0x00003c00`. CPU, DMA and debugger stores use the same rule. USB DPSRAM retains its
other bytes. RP2350 SHA-256 WDATA consumes only the transferred bytes.

## USB host

RP2040 and RP2350 firmware can talk to [USB devices](../connecting.md#usb-devices)
at full or low speed, directly or through a hub. Firmware starts transfers on EPx
and can ask the controller to poll up to 15 interrupt endpoints in the background.

mimop times packets without bit stuffing or cable delay, treats undriven lines as
low and samples packets at the token. It uses the minimum two-bit gap and a
16-bit response timeout (17 with `MULTI_HUB_FIX`). `SIM_TIMING` shortens frame,
reset and suspend timers by a factor of four. On RP2350 the retry count saturates
at 1023 and resets on START_TRANS, and SM_STATE reports idle (0), waiting (1)
or transferring (2). Call `lose_usb_host_status()` on either system to inject
RP2040-E16 or RP2350-E12 at the next frame or packet completion.

## USB device

The register audit covers [RP2040 §§4.1.2–4.1.4][rp2040] and [RP2350 §§12.7.2–12.7.5][rp2350].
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

USB clock loss and unplugging cancel in-flight work. [RP2350 §12.7.2.2.3][rp2350] describes
waking the USB controller from **bus suspend**. For chip DORMANT, configure
`USB_MUXING.USBPHY_AS_GPIO` and `IO_QSPI.DORMANT_WAKE_INTE` and drive the pins
with `Rp2350System::set_usb_gpio_input(dp, dm)`. The documented wake sources
do not include an independent LPOSC-powered USB packet receiver.

### Using the virtual host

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

### USB boot

A chip without a program in flash, or one reset with BOOTSEL held, enters BOOTSEL mode and shows a
USB drive, `RPI-RP2` or `RP2350`. A UF2 file copied there goes to flash, or to RAM, and the chip
restarts into it. In the [browser](../browser.md#bootsel-mode), drop the file on the page.

mimop can do this without a boot ROM image. It then checks the family, addresses and block numbers
of the file as the boot ROM does, but there is no USB traffic. Flash with a partition table, and
BOOTSEL mode with the drive switched off, need the boot ROM image. With the
[real boot ROM](../debugging.md#boot-roms), the ROM itself provides the drive and the PICOBOOT
interface, and `mimop run fw.uf2 --boot rom-usb` copies a UF2 file to that drive and runs it.

## Cores and boot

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
  tables ([§2.8.3.2][rp2040]). `reset_usb_boot` enters [BOOTSEL mode](#usb-boot). Scientific functions use host math.
  Exact ROM rounding near range limits and the sign of infinities substituted
  for NaNs are unverified. Out-of-range trigonometric calls halt.
- **RP2350**, Arm and RISC-V: lookup, flash erase and program, `otp_access`, `reboot`,
  `bootrom_state_reset`, `set_bootrom_stack` and `get_sys_info(CHIP_INFO)`, which reports a
  device ID of zero. `reboot` can enter [BOOTSEL mode](#usb-boot).

With the [real boot ROM](../debugging.md#boot-roms), all ROM functions are available, on the RP2350
on both architectures.

RP2040 Rescue DP assertion records HAD_PSM_RESTART. DirectElf acknowledges
the restart flag and halts on release. RomFlash leaves acknowledgement to the ROM.

[RP2040 §2.4.2.9][rp2040] limits `AIRCR.SYSRESETREQ` to the requesting processor
core. The other processor, debug and PMU retain state. Unmapped CPU accesses
raise HardFault under the default delivery policy. RP2350 firmware and the
Arm probe share each core's DWT cycle counter ([§3.7.5, Table 150][rp2350]).

The RP2350 DCP executes all instructions in [§3.6.2.5][rp2350]. Each core has separate
Secure and Non-secure registers. SDK interrupt handlers can test the engaged
flag and save only an active instance. The datasheet omits the reciprocal
and inverse square root table entries, the raw status layout and the
version value. The model computes Q31 seeds, uses the SDK save protocol
and returns version zero. Raw reads and fast math can differ from hardware.

RCP uses the [§3.6.3.6][rp2350] generators and output bits 6–0. The text leaves open
whether to sample before or after advancing the generators and whether a
failed check advances them. The model samples first and advances on success.
The instruction listing and SDK use odd parity despite [§3.6.3.3][rp2350] specifying even
parity. A salt write from core 1 faults. The text assigns writes to core 0
without specifying the result on core 1. Faults raise NMI on both cores. An RCP instruction after that stalls its core until a
reset, such as that of the watchdog. mimop halts and reports the first fault when both cores have stalled and no watchdog runs.

Use `run_pin_reset()` or `inject_brownout()` at a step boundary. RP2350 also
accepts `inject_glitch(0..=3)`. A forced detector event latches its status
and resets the chip when armed. POWMAN tracks reset sources, including RUN,
BOR, watchdog and P1 wake. `glitch_sensitivity` reports the effective
two-bit setting to the host. Injection represents a detector firing.
The reset lasts the nominal 120 µs. [Table 1006][rp2350] gives ARM precedence
over DISARM, while [§10.9.2][rp2350] requires DISARM to be inactive. The model
follows Table 1006. Voltage ramps, physical trigger thresholds and
simultaneous reset causes are unspecified.

## SIO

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

## GPIO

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

## UART, SPI and I2C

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
when RTSEN is set. See [RP and STM32 serial wiring](../connecting.md#rp-and-stm32-serial-wiring) for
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
([RP2040 §4.3.8][rp2040], [RP2350 §12.2.8][rp2350]).

The Pico SDK register headers for both chips set `I2C_DYNAMIC_TAR_UPDATE`,
`IC_SMBUS` and `IC_BUS_CLEAR_FEATURE` to zero. The generic bus clear procedure
in [RP2040 §4.3.13][rp2040] and [RP2350 §12.2.13][rp2350] has no control or timeout registers on
these chips. `IC_COMP_PARAM_1` reads as zero.

To connect devices, see [SPI and I2C components](../connecting.md#spi-and-i2c-components)
and [I2C targets](../connecting.md#i2c-targets). A
[component written in Rust](../connecting.md#components-written-in-rust) must be on
GP0–GP29. The I2C master checks that both pins select I2C and read high, and a custom
target can return extra peripheral clock cycles from `I2cTarget::stretch_cycles`
before each data byte. The default is zero.

## Flash controller and XIP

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
Prefetches count when the CPU issues a bus request. [RP2350 §3.7.4.9.12][rp2350] gives
a typical eight-byte lead but does not specify a speculative fetch schedule.
Both options are saved. In a
`mimop.toml` board entry use `xip_cache_exact = true` or `xip_strict = true`.
The system API is `configure_xip_cache(exact, strict)` after loading the image,
before the first instruction.

For RP2040 and RP2350, poll the external NOR status register to wait for
program or erase completion. XIP cache invalidation is a separate operation.
Timed serial transactions use typical program and
erase durations from the AC characteristics of the flash chip that the
[board](../boards.md) carries, such as the [W25Q16JV](https://akizukidenshi.com/goodsaffix/w25q16jv.pdf#page=63). Array bytes change before BUSY clears. Direct boot ROM
shortcuts skip the serial delay.

On RP2350, use `--component aps6404` for 8 MiB of PSRAM on QMI CS1.
Select CS1 in direct mode, send 0x35 to enter QPI, then configure M1 for
quad reads (0xeb) and writes (0x38) and set WRITABLE_M1. Clean a dirty line
before reading its contents through an uncached alias. Invalidation discards
dirty bytes. In default mode write misses alternate ways within each set. Clean reads
do not advance replacement, so eviction order differs from silicon. Pinning
selects a physical way with bit 13 and preserves the bytes in that slot.

[RP2040 Table 600][rp2040] covers FIFO addresses through 60 bits. The model uses
right-aligned words with the high part first. The datasheet does not specify
the order of multiple address words. Mapped XIP has a separate 32-bit
address limit ([§4.10.10.6.1][rp2040]). In exact mode a configured SSI miss charges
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
([§4.4.1.1][rp2350]).

## DMA and PIO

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
ACCESSCTRL.CORESIGHT_TRACE. The FIFO starts held in flush ([§3.5.7.3][rp2350]).

With `OUT_STICKY`, the most recent OUT or SET to pins or directions keeps
competing with writes from other state machines. The highest numbered machine
wins per pin, independently for level and direction. Side-set wins within one
machine. With `INLINE_OUT_EN`, a zero at `OUT_EN_SEL` in the OUT data releases
the write. SM_RESTART also releases it. Without another writer the pad latch
keeps its value.

On the RP2350, each block sees GPIO0–31 or GPIO16–47 according to `GPIOBASE`.
Inputs pass through two system clocks of synchronisation unless the corresponding
`INPUT_SYNC_BYPASS` bit is set.

## Deep sleep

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

## Other peripherals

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
internal TPIU output are missing. See the [debug audit](../debugging.md#rp2350-debug-audit).
The TRNG takes the programmed time for its 192 bits: one sample every `SAMPLE_CNT1`
cycles, and about four samples for each bit unless the decorrelator is bypassed. The samples
come from a deterministic generator, so each run gives the same numbers. They are not
random, and firmware that needs unpredictable numbers must be tested on a chip. The
decorrelator and CRNGT checks run on these samples and raise their interrupts.
`AUTOCORR_STATISTIC` counts the tests, which always pass.

[RP2350 §4.4.6][rp2350] describes the TX FIFO write only. A read returns zero like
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

[rp2040]: https://datasheets.raspberrypi.com/rp2040/rp2040-datasheet.pdf
[rp2350]: https://datasheets.raspberrypi.com/rp2350/rp2350-datasheet.pdf

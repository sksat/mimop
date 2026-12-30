# MCU support

The CPUs and peripherals follow the datasheets and reference manuals, and tests
pin their behaviour. They have not been compared with real chips yet. The
[feature table](../README.md#mcu-features) gives the overview; this page lists
what is missing in each MCU.

If firmware uses something that is not emulated, the emulator itself stops, and
the firmware's fault handlers do not run. The message names the reason, such as
`unsupported: SLEEPDEEP (Stop/Standby) at PC 0x08000a12`. Pass `--mmio lenient`
to let peripherals that are not emulated act as plain storage instead; see
[Inspect and debug](debugging.md#when-a-run-halts).

## CPU timing and sleep

- **Instruction timing.** Every Arm instruction takes one clock cycle, whatever
  it takes on the chip. Flash wait states and caches add no time. A delay loop
  tuned on a real board therefore has a different length. AVR instructions take
  the cycles of the datasheet.
- **Interrupts and faults.** Priorities, preemption, SysTick and fault handlers
  work on all Arm cores. Exception entry adds no cycles.
- **Sleep.** `WFI` and `WFE` sleep until the next event. The deep sleep modes,
  which also stop clocks or power (Stop and Standby on the STM32), work on the
  L476 (Stop 0, 1 and 2; Standby only while the IWDG runs) and on the H743 and
  H753. The other STM32 halt. The dormant state of the RP2040 and RP2350 does not
  stop the clocks.

## GPIO on the RP2040 and RP2350

For a button wired to ground, enable the input and pull-up in `PADS_BANK0`.
On RP2350, also clear `ISO`. Drive the pin low to press the button and
release it to read high again.

An enabled output takes priority over an external drive. With both absent,
the pull-up reads high, the pull-down reads low, and enabling both holds
the last level. A floating pin with neither pull reads low. Both chips
reset with the pull-down selected. `OD` disables output and `IE=0` makes
the input read zero. RP2350 starts isolated with input disabled. Setting
`ISO` freezes the current pad controls.

With RP2350-E9 enabled (A2), an input released from high can stay high
even with the internal pull-down. The emulator approximates this by
retaining high until a strong low drive or input disable clears the leakage.

Both cores can receive rising-edge, falling-edge and level interrupts via
`IO_IRQ_BANK0`. The bank covers GPIO0–29 on RP2040 and GPIO0–47 on RP2350.
Each core has its own enable mask. An output can trigger its own interrupt.
On RP2350, `GPIO_NSMASK` selects the Secure or Non-secure interrupt line.
Full TrustZone isolation is unavailable.

While all interrupt enables and forces are zero, the emulator skips edge
tracking. Clear stale edges before enabling a pin, as the Pico SDK and Embassy
do. Enabling interrupts switches execution to single ticks. WFI and WFE
work, but the `DORMANT_WAKE` registers do not model dormant power transitions.
QSPI interrupts are unavailable. Enabling one stops strict execution and
produces a warning in lenient mode.

## SPI on the RP2040 and RP2350

SPI0 and SPI1 work as a master in Motorola format, with 4 to 16 bits per frame,
timed loopback, FIFO interrupts and DMA. Slave mode, Microwire, external TI devices
and receive timeout interrupts are not emulated. A VCD shows when a frame is sent,
not its bits. To connect a flash or a display, see
[SPI and I2C components](connecting.md#spi-and-i2c-components).

## I2C on the RP2040 and RP2350

Both controllers work as a master and as a target with 7-bit addresses. The
master clock follows the programmed SCL counts. Multi-master arbitration, 10-bit
addresses, general call, START byte and SMBus are not emulated. To talk to
firmware that acts as a target, see
[I2C targets](connecting.md#i2c-targets-on-the-rp-boards).

For [Rust components](connecting.md#components-written-in-rust), use GP0–GP29.
The RP master checks that both pins select I2C (FUNCSEL 3) and read high
at bus events. A custom target cannot stretch the clock.

## RP2040

- Dual core, both PIO blocks, DMA, RTC and watchdog. The usual pico-sdk and
  embassy-rp firmware runs unmodified.
- An ELF starts at its vector table, with flash already set up. To run the real
  boot ROM and boot2, see [boot ROMs](debugging.md#boot-roms).
- `AIRCR.SYSRESETREQ` resets the requesting core. A bus error on an address
  without a peripheral halts instead of raising HardFault.
- `SLEEPONEXIT` and `SEVONPEND` have no effect.
- [I2C](#i2c-on-the-rp2040-and-rp2350) supports 7-bit master and target modes.
  UART flow control (RTS and CTS) has no effect.
- The 12 DMA channels support control blocks, rings, byte swapping, the
  checksum sniffer, four pacing timers and priority scheduling. DMA uses
  the CPU's peripheral register map, including atomic aliases. SIO and PPB
  accesses raise DMA bus errors. Unsupported registers follow the strict or
  lenient MMIO policy.
- Direct ELF provides SDK ROM lookup, memory and bit operations. Calls to
  USB BOOTSEL or soft-float routines stop with a diagnostic.
- DMA samples peripheral FIFO readiness, including the two-word XIP stream
  FIFO (DREQ 37). PWM wrap requests are missing. Transfers do not model
  overlapping bus phases, delayed error addresses or the RP2040-E13 abort interrupt.

## RP2350

- The Cortex-M33 cores run in the Secure state, with DSP and single-precision
  FPU. Non-secure code is not emulated.
- A RISC-V ELF runs on one Hazard3 core, started without the boot ROM. It halts
  with the reason when it needs an interrupt, sleep, the machine timer, a boot
  ROM function or the second core.
- On the Cortex-M33, pico-sdk 2.3.1 firmware runs unmodified. The Embassy
  `usb_serial` example also runs with the `rp235xa` feature.
- All three PIO blocks are version 1: the new instructions, interrupts between
  blocks, synchronized starts, random access to the RX FIFO, and `GPIOBASE` for
  GPIO 16–47. `ACCESSCTRL` does not separate the blocks. The sticky output and
  output-enable options of `EXECCTRL` have no effect, on the RP2040 either.
- The double-precision coprocessor covers part of its operations. HSTX lacks
  TMDS encoding.
- [I2C](#i2c-on-the-rp2040-and-rp2350) supports 7-bit master and target modes.
  UART flow control (RTS and CTS) has no effect.
- The 16 DMA channels support the RP2040 features above, reverse and
  double-stride addressing, self-trigger and endless mode. Completion follows
  the final write. FIFO and bus timing have the same limits as on RP2040.
  SRAM bank contention and UARTDMACR gating are missing.
- DMA uses ACCESSCTRL as a Secure privileged master. The DMA MPU
  (MPU_CTRL, MPU_BAR and MPU_LAR), channel and IRQ security levels
  (SECCFG_CHx and SECCFG_IRQx) and SECCFG_MISC restrictions on timers
  and the sniffer are missing.
- DMA can drive the QMI direct-mode FIFOs with ACCESSCTRL permission.
- Direct ELF supports ROM table lookup, flash operations, `bootrom_state_reset` and
  `get_sys_info(CHIP_INFO)` with a zero device ID. Use the
  [real boot ROM](debugging.md#boot-roms) for other ROM functions.

## ATmega328P

- Timer0–2, ADC, SPI, TWI, EEPROM, external interrupts, analog comparator and
  watchdog. Arduino sketches built with PlatformIO run unmodified.
- The UNO profile starts sketches at address zero because mimop ships without
  a bootloader. The default high fuse is `0xDF` (BOOTRST=1). A physical UNO
  uses `0xDE` (BOOTRST=0), which starts execution in the 512-byte boot
  section at byte address `0x7E00`. To use that setting, supply an image that
  includes code there, for example
  `mimop run combined.hex --board arduino-uno --hfuse 0xDE`.
- The other defaults are `--lfuse 0xFF --efuse 0xFD --lock-bits 0xFF`.
  Pass the actual bytes, with zero for a programmed bit. Software can read
  the bytes with LPM. BOOTSZ, BOOTRST and the boot lock bits control execution
  and access. The clock stays at 16 MHz. Restoring a state restores its fuses.
- SPM erases and writes 128-byte pages and programs lock bits. Each operation
  takes 4.5 ms. Unloaded flash bytes read as `0xFF`. Execution stops with a
  reason for SPM outside the boot section, a duplicate word load, a reserved
  signature address or a read or fetch from the blocked RWW section.
  The oscillator calibration byte is a fixed `0x80`.
- TWI (I2C) works as master only.
- Timer2 does not run from an external crystal (`ASSR`).
- `SLEEP` does nothing. The ADC triggers itself only in free running mode.

## STM32

| | Works | Halts |
|---|---|---|
| Timers | up-counting, compare, PWM, input capture, DMA on update and compare | down- and centre-aligned counting, slave mode, complementary outputs, break input, DMA on trigger and commutation |
| UART | asynchronous mode, DMA, interrupts | on the G071, L476, H743 and H753: synchronous mode, half-duplex, LIN, IrDA, smartcard, RS-485. On the F103, F411 and F446 these and flow control have no effect |
| SPI | master, DMA, interrupts | slave, I2S, hardware CRC, half-duplex, receive-only |
| I2C | 7-bit master, DMA, interrupts | slave, 10-bit addresses, SMBus, PEC |
| Flash | reading, wait states, programming and erasing | changing option bytes, except write protection on the H743 and H753 |
| Watchdogs | IWDG, WWDG, early warning on IRQ 0, reset flags and debug freeze. Enabling WWDG1 on the H743 or H753 before setting RCC_GCR.WW1RSC breaks an operating condition (`--op-limits`) | |
| Other | | RTC (except H743 and H753 backup registers), CRC unit, CAN |

**USB.** Firmware must supply a 48 MHz USB clock. Use the embedded full-speed PHY,
AF10 on PA11/PA12 for OTG_FS, and CPU transfers. High speed, ULPI,
isochronous transfers, USB DMA and remote wakeup are unsupported.
On F103, enabling CAN1 and USB together stops execution because they share
the packet memory.

**Watchdogs.** Use the `watchdog-reset` fault to inject an IWDG reset. With `--verbose`, the
CLI reports the last watchdog source and tick. Firmware can read accumulated
flags in RCC_CSR (RCC_RSR on H7) and clear them with RMVF.

IWDG uses a nominal 40 kHz clock on F103 and 32 kHz elsewhere. G071, L476
and H7 support the IWDG refresh window. On L476 and H7 the independent
watchdog runs through Stop and Standby by default. L476 freeze options are
configured by the host. H7 firmware can program them through FLASH_OPTSR_PRG.

Exceeding a clock or voltage limit prints a warning and continues. Pass
`--op-limits strict` to halt on it.

Details per chip:

- **F103** has injected conversions and an analog watchdog on both ADCs, but not
  the dual ADC modes. The LSE is ready at once.
- **F411 and F446** convert regular ADC sequences only. The F446 has the F411's
  peripherals; what only the F446 has (USART3, UART4/5, TIM6–8 and 12–14,
  ADC2/3 and others) is missing.
- **L476** has Stop 0, 1 and 2 with wake-up from pins and UARTs, but no
  Shutdown. Its three ADCs convert regular sequences only.
- **G071** has no USART3/4, LPTIM, DAC, comparators or USB PD.
- **H743 and H753** have GPIO A–K, nine UARTs, SPI1–6, I2C1–4, DMA1/2, BDMA,
  MDMA, Ethernet, QUADSPI in indirect mode, Stop, Standby and a
  double-precision FPU. The H753 adds HASH and CRYP. Missing are LPTIM, HRTIM,
  external memory on FMC and memory-mapped QUADSPI.
  The caches hold no data of their own, so a missing cache flush before a DMA
  transfer goes unnoticed.
- **DAC on the H743 and H753** supports immediate and software-triggered
  output on both channels. The voltage is 3.3 V × DOR / 4096. A connected DAC
  takes priority over an external input on the same pad. Settling time, loading
  and buffer errors are omitted. Hardware triggers, DAC DMA, wave generation,
  calibration and sample-and-hold halt execution.
- **RTC backup registers on the H743 and H753** retain 32 words across system
  reset. Enable RTCAPBEN for word accesses and set DBP for writes. VSWRST
  clears all 32 words. Calendar, alarms, wakeup, tamper and WPR are unsupported.
- **RAMECC on the H743 and H753** monitors three domains and shares IRQ 145.
  RAM produces no spontaneous errors. Explicit reports latch flags and can
  capture the address and data. ECC codes and bit correction are omitted.
- **ADCs of the H743 and H753**: ADC1–3 convert regular and injected sequences at
  8 to 16 bits, started by software, timers or EXTI pins, with DMA, oversampling,
  offsets, analog watchdogs and differential inputs. Conversions take as long as
  in the reference manual and are free of noise and error. Without DMA, read the
  data register after each conversion: as on the chip, the end-of-sequence flag
  appears only when the last result reaches that register. Dual mode, the
  injected queue, DFSDM, and triggers from HRTIM or LPTIM halt. If a differential
  input leaves its negative channel out of PCSEL, `mimop` warns and takes that
  side as 0 V. ST's HAL does this on ADC3, and Zephyr on every ADC.
  The [board notes](../board/nucleo-h743zi2/README.md#analog-inputs) list the
  channel numbers for input files, scenarios and the web UI.
- **Flash on the other STM32**: the F103C8 programs halfwords and erases 1 KiB
  pages. The F411RE and F446RE program bytes, halfwords or words and erase
  sectors. The G071RB and L476RG program aligned double words and erase 2 KiB
  pages. Fast row programming and ECC errors are missing.
- **Flash on the H743 and H753**: firmware can program and erase both banks,
  lock and unlock them, use the FLASH interrupt and write-protect sectors.
  Operations take the typical times of the datasheet, and code or data in a busy
  bank waits until it is done. Programming a word twice without an erase makes it
  unreadable (a double ECC error), which real chips may or may not do. Bank swap,
  the CRC unit, option bytes other than write protection, and DMA into flash or
  from a busy bank halt.

## CH32X035

An ELF starts at its entry point. The 62 KiB of flash start at address 0 and also
appear at 0x08000000; the 20 KiB of SRAM start at 0x20000000. Firmware for the
factory TinyUF2 bootloader starts at 0x4000. Load its ELF directly, because the
bootloader and UF2 files are not supported.

- The QingKe V4C core lacks the XW compressed instructions. Every instruction
  takes one HCLK cycle.
- Working: interrupts (PFIC, EXTI), SysTick, TIM2, asynchronous 8N1 USART, and
  DMA for the USARTs.
- Missing: ADC, SPI, I2C, the other timers, watchdogs, flash writing and USB.

## nRF52840

An ELF is linked for 1 MiB of flash at address 0 and 256 KiB of RAM at
0x20000000, without SoftDevice or a bootloader.

- Working: GPIO with SENSE, GPIOTE, PPI, RTC and TIMER.
- The clock, power, FICR, UICR and NVMC registers cover what firmware does at
  startup. Flash cannot be written.
- Missing: UART, SPI, I2C, SAADC, PWM, watchdog, RNG, TEMP, USB and the radio.
- Clock startup times, the order of simultaneous events and the fixed PPI
  channels are based on Nordic's register descriptions and example firmware.
  They still have to be checked against the Product Specification.

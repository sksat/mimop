# Board support

The behaviour follows the datasheets and reference manuals and is pinned by
tests. It has not been compared with real chips yet.

If firmware uses something that is not emulated, the emulator itself stops, and
the firmware's fault handlers do not run. The message names the reason, such as `unsupported: SLEEPDEEP (Stop/Standby) at PC 0x08000a12`. Pass
`--mmio lenient` to let peripherals that are not emulated act as plain storage
instead; see [Inspect and debug](debugging.md#when-a-run-halts).

## Pins and ports

| Board | Clock at reset | LED | Button | UART 0 | More UARTs with input |
|---|---|---|---|---|---|
| `pico` | 125 MHz | GPIO25 | | UART0 | UART1 |
| `xiao-rp2040` | 125 MHz | red GPIO17, green GPIO16, blue GPIO25, active low; NeoPixel | | UART0 | UART1 |
| `pico2` | 150 MHz | GPIO25 | | UART0 | UART1 |
| `xiao-rp2350` | 150 MHz | GPIO25, active low; NeoPixel | | UART0 | UART1 |
| `nrf52840-dk` | 64 MHz | LED1–LED4 on P0.13–P0.16, active low | B1–B4 on P0.11, P0.12, P0.24, P0.25, active low | | |
| `xiao-nrf52840` | 64 MHz | red P0.26, green P0.30, blue P0.06, active low | | | |
| `xiao-ch32x035` | 8 MHz (48 MHz HSI / 6) | PA4, active low | R (PB12), B (PC17) | USART1 (D6/D7) | |
| `arduino-uno` | 16 MHz | D13 | | USART0 | |
| `blue-pill` | 8 MHz | PC13, active low | | USART1 (PA9/PA10) | USART2, USART3 |
| `nucleo-f411re`, `nucleo-f446re` | 16 MHz | LD2 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-l476rg` | 4 MHz | LD2 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-g071rb` | 16 MHz | LD4 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-h743zi2`, `nucleo-h753zi` | 64 MHz | LD1 (PB0), LD2 (PE1), LD3 (PB14) | B1 (PC13) | USART3 (PD8/PD9) | |

UART 0 on a Nucleo is the ST-LINK virtual COM port.

On `pico`, `pico2`, `xiao-rp2040`, `xiao-rp2350`, `blue-pill`,
`nucleo-h743zi2` and `nucleo-h753zi`, the Rust API
`BoardInput::usb()` provides a full-speed host for the first CDC ACM serial
port. The cable starts unplugged. Call `set_cable(true)` and run the board
until `status()` returns `Ready` before exchanging bytes with `send` and
`receive`. Hazard3 firmware must poll USB registers. Enabling the USB
interrupt can halt the core when IRQ 14 is asserted.
Firmware that acts as a USB host, and USB boot, are unsupported.

## I2C on RP boards

On Pico, Pico 2 and the two XIAO RP boards, an external master can talk to
firmware running as an I2C target. For example, this input script writes
register number 3 to address 0x17 on I2C0, then reads two bytes at 100 kHz.

```toml
version = 1
[[event]]
tick = 2000000
i2c = { bus = 0, address = 0x17, write = [3], read = 2, restart = true, hz = 100000 }
```

Use bus 0 or 1. Schedule the request after firmware enables the target.
Omit `restart` for a STOP followed by a new START. The `i2c` method in Rust
and TypeScript scenarios accepts the same fields. In Rust, submit an
`I2cTransfer` with `BoardInput::i2c_transfer`. After the final STOP,
`BoardInput::take_i2c_result` returns the bus number, an ACK flag for each
address and write byte in order, and the bytes read. A target can hold SCL
low while it waits for firmware to supply data or free RX FIFO space.

For a local connection in Rust, call
`board.soc_mut().periph.i2c_bus.wire([4, 5, 6, 7])?` to connect GP4 to GP6
(SDA) and GP5 to GP7 (SCL). Firmware must select I2C on all four pins.
The array lists SDA0, SCL0, SDA1 and SCL1 in that order. To attach a model
directly to I2C0, use `board.soc_mut().periph.i2c_bus.port(0).attach(model)`.
The master clock follows the programmed SCL counts. Multi-master arbitration,
10-bit addresses, general call, START byte and SMBus are unsupported.

## Tools

| | ATmega328P | RP2040 | RP2350 | Other STM32 | STM32 H743 / H753 | CH32X035 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|
| UART, waveforms, scenarios, saved states | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| RTT and defmt | · | ✅ | ✅ | ✅ | ✅ | ❌ |
| GDB | ❌ | ✅ | ❌ | ✅ | ✅ | ❌ |
| probe-rs | · | ✅ | ❌ | ❌ | ✅ | ❌ |
| Semihosting, `cargo test` | · | ✅ | ✅ | ❌ | ❌ | ❌ |

## Writing flash

| Who writes | ATmega328P | RP2040 | RP2350 | Other STM32 | STM32 H743 / H753 | CH32X035 |
|---|:-:|:-:|:-:|:-:|:-:|:-:|
| The firmware itself | SPM in the boot section | ✅ | ✅ | ❌ | ✅ | ❌ |
| GDB `load` | ❌ | ✅ | ❌ | ✅ | ✅ | ❌ |
| probe-rs | · | ✅ | ❌ | ❌ | ✅ | ❌ |

On RP2040 and RP2350, direct ELF boot provides synchronous flash erase
and program calls. The [real boot ROM](debugging.md#boot-roms) is optional.

## CPU

| | ATmega328P | RP2040 | RP2350 | STM32 G071 | STM32 F103 | STM32 F411, F446, L476 | STM32 H743, H753 | CH32X035 |
|---|---|---|---|---|---|---|---|---|
| Core | AVR | Cortex-M0+ | Cortex-M33 | Cortex-M0+ | Cortex-M3 | Cortex-M4F | Cortex-M7 | QingKe V4C |
| Missing instructions | none | none | none | none | none | none | none | XW |
| FPU | · | · | single | · | · | single | single and double | · |
| DWT cycle counter | · | · | ❌ | · | ✅ | ✅ | ✅ | · |

- **Instruction timing.** Every Arm instruction takes one clock cycle, whatever
  it takes on the chip. Flash wait states and caches add no time. A delay loop
  tuned on a real board therefore has a different length. AVR instructions take
  the cycles of the datasheet.
- **Interrupts and faults.** Priorities, preemption, SysTick and fault handlers
  work on all Arm cores. Exception entry adds no cycles.
- **Sleep.** `WFI` and `WFE` sleep until the next event. The deep sleep modes,
  which also stop clocks or power (Stop and Standby on the STM32), work on the
  L476 (Stop 0, 1 and 2, plus Standby with IWDG running) and the H743 / H753. The other STM32 halt. The dormant
  state of the RP2040 and RP2350 does not stop the clocks.

## GPIO on Pico and Pico 2

Both chips apply IO_BANK0 output, output-enable, input and interrupt
overrides after function selection. GPIO status reports the interrupt
signal, but GPIO interrupt delivery is incomplete.

## RP2040

- Dual core, both PIO blocks, DMA, RTC and watchdog. The usual pico-sdk and
  embassy-rp firmware runs unmodified.
- An ELF starts at its vector table, with flash already set up. To run the real
  boot ROM and boot2, see [boot ROMs](debugging.md#boot-roms).
- `AIRCR.SYSRESETREQ` resets the requesting core. A bus error on an address
  without a peripheral halts instead of raising HardFault.
- `SLEEPONEXIT` and `SEVONPEND` have no effect.
- SPI works as master only. I2C supports 7-bit master and target modes.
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
- SPI works as master only. I2C supports 7-bit master and target modes.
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

## nRF52840

Use an ARM ELF linked for 1 MiB of flash at address zero and 256 KiB of
RAM at `0x20000000`. The CLI starts at the reset vector. The model is based
on Nordic's SVD and headers and the firmware examples. Clock startup,
simultaneous events and fixed PPI routes still need verification against
the Product Specification.

```sh
mimop run dk-blinky --board nrf52840-dk --timeout 2s --rtt --verbose
mimop check xiao-blinky --board xiao-nrf52840 --timeout 2s --expect-no-halt
mimop run button --board nrf52840-dk --input press.toml --timeout 1s --vcd button.vcd --vcd-signals gpio11,gpio13
```

Use `--verbose` for LED changes with tick counts and `--rtt` for RTT text
or defmt logs. To press the first DK button after half a second, put this
in `press.toml`. The buttons have pull-ups. A press drives the pin low.

```toml
version = 1
[[event]]
tick = 32000000
button = "B1"
pressed = true
```

GPIO numbers 0–31 select P0.00–P0.31 and 32–47 select P1.00–P1.15.
Use `--input` for either port. VCD aliases use underscores, as in `P1_15`.
On XIAO, D0 through D10 map in order to GPIO 2, 3, 28, 29, 4, 5, 43, 44,
45, 46 and 47.

Both boards support saved states, GPIO sensing, GPIOTE, PPI, RTC and TIMER.
The power and nonvolatile memory registers cover firmware startup only.
UART, SPI, I²C, SAADC, PWM, watchdog, RNG, temperature measurements, USB
and radio access stop execution. SoftDevice, UF2, GDB and the web UI are
outside this model.

## CH32X035

The Seeed Studio XIAO CH32X035 uses the CH32X035G8U6 and runs RV32 ELF files from their entry
point. The 62 KiB flash starts at 0 and also appears at 0x08000000. SRAM
starts at 0x20000000 and holds 20 KiB. Applications linked for the factory
16 KiB TinyUF2 layout start at 0x4000. Load the application ELF directly.
The bootloader, UF2 files, USB and debugger connections are unsupported.

Use PA0 = 0, PB0 = 16 and PC0 = 32 for numbered GPIOs. Inputs also accept
pad names and D0 through D17. In order, D0–D10 are PA0–3, PC19, PC18,
PB10, PB11 and PA5–7. D11–D17 are PC3, PB0, PB3, PB4, PB1, PB6 and PB7.
D15 also connects to PB5. R grounds PB12 and B pulls USB D+ high.
Observe the WS2812 data on PB8. Colour decoding and the PC0 half-battery
ADC reading enabled by PB9 are unavailable.

The clock advances in 48 MHz ticks. Each instruction takes one HCLK.
PFIC, EXTI, SysTick, TIM2, asynchronous 8N1 USART and USART DMA requests
are partially modelled. UART 0 sends on PB10 and receives on PB11.
The web sample prints `XIAO`, echoes received bytes and blinks the green
LED until the first press of R. The LED then follows R.

## STM32

The Blue Pill USB connector uses an external pull-up (R10). Driving PA12
low disconnects the device. On the two Nucleo-144 boards, use the user
connector CN13 (OTG2). On Nucleo-F411RE, F446RE and L476RG, call
`board.wire_usb_pa11_pa12()` to attach an external connector to the Morpho
headers. Until then, `board.usb()` returns `None`.

Firmware must supply a 48 MHz USB clock. Use the embedded full-speed PHY,
AF10 on PA11/PA12 for OTG_FS, and CPU transfers. High speed, ULPI,
isochronous transfers, USB DMA and remote wakeup are unsupported.
On F103, enabling CAN1 and USB together stops execution because they share
the packet memory.

Other STM32 limits are listed below.

| | Works | Halts |
|---|---|---|
| Timers | up-counting, compare, PWM, input capture, DMA on update and compare | down- and centre-aligned counting, slave mode, complementary outputs, break input, DMA on trigger and commutation |
| UART | asynchronous mode, DMA, interrupts | on the G071, L476, H743 and H753: synchronous mode, half-duplex, LIN, IrDA, smartcard, RS-485. On the F103, F411 and F446 these and flow control have no effect |
| SPI | master, DMA, interrupts | slave, I2S, hardware CRC, half-duplex, receive-only |
| I2C | 7-bit master, DMA, interrupts | slave, 10-bit addresses, SMBus, PEC |
| Flash | reading, wait states | writing and erasing (works on the H743 and H753) |
| Watchdogs | IWDG, WWDG, early warning on IRQ 0, reset flags and debug freeze. Enabling WWDG1 on the H743 or H753 before setting RCC_GCR.WW1RSC breaks an operating condition (`--op-limits`) | |
| Other | | RTC, CRC unit, CAN |

Use the `watchdog-reset` fault to inject an IWDG reset. With `--verbose`, the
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
- **L476** has Stop 0, 1 and 2 with wake-up from pins and UARTs, but no Standby
  or Shutdown. Its three ADCs convert regular sequences only.
- **G071** has no USART3/4, LPTIM, DAC, comparators or USB PD.
- **H743 and H753** have GPIO A–K, nine UARTs, SPI1–6, I2C1–4, DMA1/2, BDMA,
  MDMA, Ethernet, QUADSPI in indirect mode, Stop, Standby and a
  double-precision FPU. The H753 adds HASH and CRYP. Missing are LPTIM, HRTIM,
  external memory on FMC and memory-mapped QUADSPI.
  The caches hold no data of their own, so a missing cache flush before a DMA
  transfer goes unnoticed.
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
- **Flash on the H743 and H753**: firmware can program and erase both banks,
  lock and unlock them, use the FLASH interrupt and write-protect sectors.
  Operations take the typical times of the datasheet, and code or data in a busy
  bank waits until it is done. Programming a word twice without an erase makes it
  unreadable (a double ECC error), which real chips may or may not do. Bank swap,
  the CRC unit, option bytes other than write protection, and DMA into flash or
  from a busy bank halt.

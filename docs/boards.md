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
| `arduino-uno` | 16 MHz | D13 | | USART0 | |
| `blue-pill` | 8 MHz | PC13, active low | | USART1 (PA9/PA10) | USART2, USART3 |
| `nucleo-f411re`, `nucleo-f446re` | 16 MHz | LD2 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-l476rg` | 4 MHz | LD2 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-g071rb` | 16 MHz | LD4 (PA5) | B1 (PC13) | USART2 (PA2/PA3) | |
| `nucleo-h743zi2`, `nucleo-h753zi` | 64 MHz | LD1 (PB0), LD2 (PE1), LD3 (PB14) | B1 (PC13) | USART3 (PD8/PD9) | |

UART 0 on a Nucleo is the ST-LINK virtual COM port.

## Tools

| | RP2040 | RP2350 | ATmega328P | STM32 except H7 | H743 / H753 |
|---|:-:|:-:|:-:|:-:|:-:|
| UART, waveforms, scenarios, saved states | ✅ | ✅ | ✅ | ✅ | ✅ |
| RTT and defmt | ✅ | ✅ | · | ✅ | ✅ |
| GDB | ✅ | ❌ | ❌ | ✅ | ✅ |
| probe-rs | ✅ | ❌ | · | ❌ | ✅ |
| Semihosting, `cargo test` | ✅ | ✅ | · | ❌ | ❌ |

## RP2040

- Dual core, both PIO blocks, DMA, RTC and watchdog. The usual pico-sdk and
  embassy-rp firmware runs unmodified.
- An ELF starts at its vector table, with flash already set up. To run the real
  boot ROM and boot2, see [boot ROMs](debugging.md#boot-roms).
- `AIRCR.SYSRESETREQ` halts. A bus error on an address without a peripheral
  halts instead of raising HardFault.
- `SLEEPONEXIT` and `SEVONPEND` have no effect.

## RP2350

- The Arm cores run in the Secure state, with DSP and single-precision FPU.
  The RISC-V cores and Non-secure code are not emulated.
- pico-sdk 2.3.1 firmware runs unmodified. Embassy has not been tried.
- PIO runs the RP2040 instruction set. The RP2350 additions (new instructions,
  `GPIOBASE` for GPIO 16–47, random access to the RX FIFO) are missing.
- The double-precision coprocessor covers part of its operations. HSTX lacks
  TMDS encoding.
- Boot ROM functions halt, except table lookup and `bootrom_state_reset`. Use
  the [real boot ROM](debugging.md#boot-roms) if firmware writes flash.

## ATmega328P

- All instructions, Timer0–2, ADC, SPI, TWI, EEPROM, external interrupts, analog
  comparator and watchdog. Arduino sketches built with PlatformIO run unmodified.
- There is no bootloader; firmware is loaded straight into flash.
- `SLEEP` does nothing. The ADC triggers itself only in free running mode.

## STM32

These limits are the same on all STM32 boards:

| | Works | Halts |
|---|---|---|
| Timers | up-counting, compare, PWM, input capture, DMA on update and compare | down- and centre-aligned counting, slave mode, complementary outputs, break input, DMA on trigger and commutation |
| SPI | master, DMA, interrupts | slave, I2S, hardware CRC, half-duplex, receive-only |
| I2C | 7-bit master, DMA, interrupts | slave, 10-bit addresses, SMBus, PEC |
| Flash | reading, wait states | writing and erasing (works on the H743 and H753) |
| Other | | RTC, watchdogs, CRC unit, USB, CAN |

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
  double-precision FPU. The H753 adds HASH and CRYP. Missing are ADC, LPTIM,
  HRTIM, external memory on FMC and memory-mapped QUADSPI.
  The caches hold no data of their own, so a missing cache flush before a DMA
  transfer goes unnoticed.
- **Flash on the H743 and H753**: firmware can program and erase both banks,
  lock and unlock them, use the FLASH interrupt and write-protect sectors.
  Operations take the typical times of the datasheet, and code or data in a busy
  bank waits until it is done. Programming a word twice without an erase makes it
  unreadable (a double ECC error), which real chips may or may not do. Bank swap,
  the CRC unit, option bytes other than write protection, and DMA into flash or
  from a busy bank halt.

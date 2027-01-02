# MCU support

The table lists the emulated microcontrollers. Each page has the state of every function of the chip,
its limits and the documents of the manufacturer. Two more pages compare related chips and describe
what they share.

| MCU | Core | Boards | Related chips |
|---|---|---|---|
| [ATmega328P](mcu/atmega328p.md) | AVR | Arduino UNO, Arduino Nano | · |
| [RP2040](mcu/rp2040.md) | 2 × Cortex-M0+ | Pico, XIAO RP2040 | [RP2040 and RP2350](mcu/raspberry-pi.md) |
| [RP2350](mcu/rp2350.md) | 2 × Cortex-M33 or Hazard3 | Pico 2, XIAO RP2350 | [RP2040 and RP2350](mcu/raspberry-pi.md) |
| [STM32G071](mcu/stm32g071.md) | Cortex-M0+ | Nucleo-G071RB | [STM32](mcu/stm32.md) |
| [STM32F103](mcu/stm32f103.md) | Cortex-M3 | Blue Pill | [STM32](mcu/stm32.md) |
| [STM32F411](mcu/stm32f411.md) | Cortex-M4F | Nucleo-F411RE | [STM32](mcu/stm32.md) |
| [STM32F446](mcu/stm32f446.md) | Cortex-M4F | Nucleo-F446RE | [STM32](mcu/stm32.md) |
| [STM32L476](mcu/stm32l476.md) | Cortex-M4F | Nucleo-L476RG | [STM32](mcu/stm32.md) |
| [STM32H743, STM32H753](mcu/stm32h743.md) | Cortex-M7 | Nucleo-H743ZI2, Nucleo-H753ZI | [STM32](mcu/stm32.md) |
| [CH32X035](mcu/ch32x035.md) | QingKe V4C (RISC-V) | XIAO CH32X035 | · |
| [nRF52840](mcu/nrf52840.md) | Cortex-M4F | nRF52840 DK, nRF52840 Dongle, XIAO nRF52840 | · |

The [feature table](../README.md#mcu-features) in the README compares all of them at a glance.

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
[datasheet][atmega328p].

The DWT cycle counter (`CYCCNT`) counts at the CPU clock. On the STM32H743 and H753 the DWT
is locked after power-on, and firmware must write `0xC5ACCE55` to `DWT_LAR`
(`DWT::unlock()` in the `cortex-m` crate) before it can start the counter.

## Sleep modes

On the Arm and RISC-V cores, `WFI` and `WFE` sleep until the next interrupt or event. Deep
sleep modes also stop clocks or power:

| MCU | Modes | Wakes up from | Missing |
|---|---|---|---|
| ATmega328P | [Six modes](mcu/atmega328p.md#sleep) | see [AVR sleep](mcu/atmega328p.md#sleep) | · |
| RP2040 | [SLEEP, DORMANT](mcu/raspberry-pi.md#deep-sleep) | Timer, UART, pins, RTC | None |
| RP2350 | [SLEEP, DORMANT, POWMAN P0 and P1](mcu/raspberry-pi.md#deep-sleep) | Timer, UART, pins, AON timer | POWMAN rail voltages, thresholds and sequencing |
| STM32 F103 | Stop, Standby | EXTI pins and RTC. Standby: PA0, RTC alarm | Stop during SPI, I2C or USB transfers |
| STM32 F411 / F446 | Stop, Standby | EXTI pins and RTC. Standby: PA0 (also PC13 on the F446), RTC | Stop during SPI, I2C or USB transfers |
| STM32 G071 | Stop 0 and 1, Standby, Shutdown | EXTI pins, RTC, UART, I2C1 address. Standby: PA0, PC13, PA2, PC5, PB5, RTC | Stop during SPI or I2C transfers, wake-up by UART address, `SLEEPONEXIT` |
| STM32 L476 | Stop 0, 1 and 2, Standby, Shutdown | EXTI pins, RTC, UART, I2C address (only I2C3 in Stop 2). Standby: PA0, PC13, PA2, PC5, RTC | Wake-up by UART address, Stop 2 from low-power Run |
| STM32 H743 / H753 | Stop, Standby | EXTI pins, RTC, UART, I2C address. Standby: `WKUP` pins, RTC | Domains in different power modes |

On the STM32, the firmware goes on after Stop and restarts after Standby or Shutdown.
The oscillators start without a delay. The emulator halts with a message when the firmware
uses one of the missing features.

## Errata

mimop reproduces errata of the [ATmega328P](mcu/atmega328p.md#errata), the
[RP2040](mcu/rp2040.md#errata) and the [RP2350](mcu/rp2350.md#errata). Their pages list every
erratum of the chip, the revisions it affects and what mimop does. mimop reproduces those of the
[selected revision](../README.md#chip-revisions-and-errata), and `--errata` turns single ones on
or off. Saved states keep the revision, the package and the errata in effect.

[atmega328p]: https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-DS-DS40002061B.pdf

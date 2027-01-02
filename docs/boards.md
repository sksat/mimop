# Boards

The page of each board has its pinout, as in the browser version, and lists how much of the
hardware around the MCU mimop emulates: LEDs, buttons, flash chips, connectors, clocks and measured
voltages. What is inside the chip is listed in [MCU support](mcu.md). The
[debugging guide](debugging.md) has the commands for every board.

| Board | `--board` | MCU | Clock after reset | Related boards |
|---|---|---|---|---|
| [Arduino UNO](boards/arduino-uno.md) | `arduino-uno` | [ATmega328P](mcu/atmega328p.md) | 16 MHz | [Arduino UNO and Nano](boards/arduino.md) |
| [Arduino Nano](boards/arduino-nano.md) | `arduino-nano` | [ATmega328P](mcu/atmega328p.md) | 16 MHz | [Arduino UNO and Nano](boards/arduino.md) |
| [Raspberry Pi Pico](boards/pico.md) | `pico` | [RP2040](mcu/rp2040.md) | 125 MHz | [Raspberry Pi Pico and Pico 2](boards/raspberry-pi.md) |
| [Raspberry Pi Pico 2](boards/pico2.md) | `pico2` | [RP2350](mcu/rp2350.md) | 150 MHz | [Raspberry Pi Pico and Pico 2](boards/raspberry-pi.md) |
| [Seeed Studio XIAO RP2040](boards/xiao-rp2040.md) | `xiao-rp2040` | [RP2040](mcu/rp2040.md) | 125 MHz | [Seeed Studio XIAO](boards/xiao.md) |
| [Seeed Studio XIAO RP2350](boards/xiao-rp2350.md) | `xiao-rp2350` | [RP2350](mcu/rp2350.md) | 150 MHz | [Seeed Studio XIAO](boards/xiao.md) |
| [Seeed Studio XIAO CH32X035](boards/xiao-ch32x035.md) | `xiao-ch32x035` | [CH32X035](mcu/ch32x035.md) | 8 MHz | [Seeed Studio XIAO](boards/xiao.md) |
| [Seeed Studio XIAO nRF52840](boards/xiao-nrf52840.md) | `xiao-nrf52840` | [nRF52840](mcu/nrf52840.md) | 64 MHz | [Seeed Studio XIAO](boards/xiao.md) |
| [Blue Pill](boards/blue-pill.md) | `blue-pill` | [STM32F103](mcu/stm32f103.md) | 8 MHz | · |
| [ST Nucleo-G071RB](boards/nucleo-g071rb.md) | `nucleo-g071rb` | [STM32G071](mcu/stm32g071.md) | 16 MHz | [ST Nucleo-64](boards/nucleo-64.md) |
| [ST Nucleo-F411RE](boards/nucleo-f411re.md) | `nucleo-f411re` | [STM32F411](mcu/stm32f411.md) | 16 MHz | [ST Nucleo-64](boards/nucleo-64.md) |
| [ST Nucleo-F446RE](boards/nucleo-f446re.md) | `nucleo-f446re` | [STM32F446](mcu/stm32f446.md) | 16 MHz | [ST Nucleo-64](boards/nucleo-64.md) |
| [ST Nucleo-L476RG](boards/nucleo-l476rg.md) | `nucleo-l476rg` | [STM32L476](mcu/stm32l476.md) | 4 MHz | [ST Nucleo-64](boards/nucleo-64.md) |
| [ST Nucleo-H743ZI2](boards/nucleo-h743zi2.md) | `nucleo-h743zi2` | [STM32H743](mcu/stm32h743.md) | 64 MHz | [ST Nucleo-144](boards/nucleo-144.md) |
| [ST Nucleo-H753ZI](boards/nucleo-h753zi.md) | `nucleo-h753zi` | [STM32H753](mcu/stm32h743.md) | 64 MHz | [ST Nucleo-144](boards/nucleo-144.md) |
| [Nordic nRF52840 DK](boards/nrf52840-dk.md) | `nrf52840-dk` | [nRF52840](mcu/nrf52840.md) | 64 MHz | · |
| [nRF52840 Dongle (PCA10059)](boards/nrf52840-dongle.md) | `nrf52840-dongle` | [nRF52840](mcu/nrf52840.md) | 64 MHz | · |

A board that is not in the list can be [defined in a TOML file or in Rust](boards/custom.md).

"UART 0", "UART 1" and so on are the numbers used by options such as `--uart` and by
scenarios. An LED or button described as active low is on when its pin is low.

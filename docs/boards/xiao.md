# Seeed Studio XIAO

The XIAO boards share their size and the position of the pins D0–D10. The MCUs differ, and with
them the functions of each pin.

| Board | `--board` | MCU |
|---|---|---|
| [Seeed Studio XIAO RP2040](xiao-rp2040.md) | `xiao-rp2040` | [RP2040](../mcu/rp2040.md) |
| [Seeed Studio XIAO RP2350](xiao-rp2350.md) | `xiao-rp2350` | [RP2350](../mcu/rp2350.md) |
| [Seeed Studio XIAO CH32X035](xiao-ch32x035.md) | `xiao-ch32x035` | [CH32X035](../mcu/ch32x035.md) |
| [Seeed Studio XIAO nRF52840](xiao-nrf52840.md) | `xiao-nrf52840` | [nRF52840](../mcu/nrf52840.md) |

## Pinouts

| [XIAO RP2040](xiao-rp2040.md) | [XIAO RP2350](xiao-rp2350.md) |
|:-:|:-:|
| [<img src="../../assets/boards/xiao-rp2040.png" alt="Pinout of the XIAO RP2040" width="340">](xiao-rp2040.md) | [<img src="../../assets/boards/xiao-rp2350.png" alt="Pinout of the XIAO RP2350" width="340">](xiao-rp2350.md) |
| **[XIAO CH32X035](xiao-ch32x035.md)** | **[XIAO nRF52840](xiao-nrf52840.md)** |
| [<img src="../../assets/boards/xiao-ch32x035.png" alt="Pinout of the XIAO CH32X035" width="340">](xiao-ch32x035.md) | [<img src="../../assets/boards/xiao-nrf52840.png" alt="Pinout of the XIAO nRF52840" width="340">](xiao-nrf52840.md) |

## Parts of the boards

<!-- support:begin boards:xiao-rp2040,xiao-rp2350,xiao-ch32x035,xiao-nrf52840 -->
| Part | [XIAO RP2040](xiao-rp2040.md) | [XIAO RP2350](xiao-rp2350.md) | [XIAO CH32X035](xiao-ch32x035.md) | [XIAO nRF52840](xiao-nrf52840.md) |
|---|:-:|:-:|:-:|:-:|
| LED | ✅ | ✅ | ✅ | ✅ |
| RGB LED (WS2812) | ✅ | ✅ | ✅ | · |
| UART 0 | ✅ | ✅ | ✅ | ✅ |
| UART 1 | ✅ | ✅ | · | ✅ |
| USB | 🟡 | 🟡 | ✅ | ✅ |
| Flash chip | ✅ | ✅ | · | ✅ |
| BOOTSEL button | ✅ | ✅ | · | · |
| Reset button | ✅ | ✅ | · | ✅ |
| Battery voltage | · | ❌ | ✅ | ❌ |
| Battery charger and its LED | · | ❌ | ❌ | ❌ |
| R button | · | · | 🟡 | · |
| B button | · | · | 🟡 | · |
| [SPI and I2C targets](../connecting.md#nrf52840-serial-wiring) | · | · | · | ✅ |
| NFC antenna pads | · | · | · | ✅ |
| UF2 boot loader | · | · | · | ❌ |
| Motion sensor and microphone of the Sense version | · | · | · | ❌ |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this board

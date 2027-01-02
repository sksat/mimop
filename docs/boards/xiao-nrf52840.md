# Seeed Studio XIAO nRF52840

<img src="../../assets/boards/xiao-nrf52840.png" alt="Pinout of the XIAO nRF52840" width="420">

| | |
|---|---|
| `--board` | `xiao-nrf52840` |
| MCU | [nRF52840](../mcu/nrf52840.md) |
| Clock after reset | 64 MHz |
| Documents | [Seeed Studio wiki](https://wiki.seeedstudio.com/XIAO_BLE/) |
| Related boards | [Seeed Studio XIAO](xiao.md) |

## Parts of the board

<!-- support:begin board:xiao-nrf52840 -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | red P0.26, green P0.30, blue P0.06, all active low |
| UART 0 | ✅ | UART0 or UARTE0, TX D6, RX D7 |
| UART 1 | ✅ | UARTE1 |
| USB | ✅ | [Serial port of the firmware](../connecting.md#usb-serial-port) |
| Flash chip | ✅ | QSPI, 2 MB Puya P25Q16H |
| [SPI and I2C targets](../connecting.md#nrf52840-serial-wiring) | ✅ | SPIS0–2 and TWIS0–1 |
| Reset button | ✅ | |
| NFC antenna pads | ✅ | P0.09 and P0.10 |
| Battery voltage | ❌ | P0.31, switched by P0.14. ADC input 7 reads the voltage given with `--input` |
| Battery charger and its LED | ❌ | |
| UF2 boot loader | ❌ | |
| Motion sensor and microphone of the Sense version | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## Pin numbers

D0–D10 are P0.02, P0.03, P0.28, P0.29, P0.04, P0.05, P1.11, P1.12, P1.13, P1.14 and
P1.15. `--input` numbers P0.00–P0.31 as 0–31 and P1.00–P1.15 as 32–47; VCD signals are
also named `P1_15`.

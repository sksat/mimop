# Seeed Studio XIAO RP2040

<img src="../../assets/boards/xiao-rp2040.png" alt="Pinout of the XIAO RP2040" width="420">

| | |
|---|---|
| `--board` | `xiao-rp2040` |
| MCU | [RP2040](../mcu/rp2040.md) |
| Clock after reset | 125 MHz |
| Documents | [Seeed Studio wiki](https://wiki.seeedstudio.com/XIAO-RP2040/) |
| Related boards | [Seeed Studio XIAO](xiao.md) |

## Parts of the board

<!-- support:begin board:xiao-rp2040 -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | red GPIO17, green GPIO16, blue GPIO25, all active low |
| RGB LED (WS2812) | ✅ | Data on GPIO12. It has power while GPIO11 is high |
| UART 0 | ✅ | UART0, on the pins that the firmware selects |
| UART 1 | ✅ | UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](../connecting.md#usb-serial-port). [What is missing](../mcu/raspberry-pi.md#usb-device) |
| Flash chip | ✅ | 2 MB GigaDevice GD25Q16C |
| BOOTSEL button | ✅ | Marked BOOT. Firmware can read it, and holding it during a reset starts [BOOTSEL mode](../mcu/raspberry-pi.md#usb-boot) |
| Reset button | ✅ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

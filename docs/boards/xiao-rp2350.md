# Seeed Studio XIAO RP2350

<img src="../../assets/boards/xiao-rp2350.png" alt="Pinout of the XIAO RP2350" width="420">

| | |
|---|---|
| `--board` | `xiao-rp2350` |
| MCU | [RP2350](../mcu/rp2350.md) |
| Clock after reset | 150 MHz |
| Documents | [Seeed Studio wiki](https://wiki.seeedstudio.com/getting-started-xiao-rp2350/) |
| Related boards | [Seeed Studio XIAO](xiao.md) |

## Parts of the board

<!-- support:begin board:xiao-rp2350 -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | yellow GPIO25, active low |
| RGB LED (WS2812) | ✅ | Data on GPIO22. It has power while GPIO23 is high |
| UART 0 | ✅ | UART0, on the pins that the firmware selects |
| UART 1 | ✅ | UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](../connecting.md#usb-serial-port). [What is missing](../mcu/raspberry-pi.md#usb-device) |
| Flash chip | ✅ | 2 MB Puya P25Q16H |
| BOOTSEL button | ✅ | Marked BOOT. Firmware can read it, and holding it during a reset starts [BOOTSEL mode](../mcu/raspberry-pi.md#usb-boot) |
| Reset button | ✅ | |
| Battery voltage | ❌ | GPIO29, switched by GPIO19 |
| Battery charger and its LED | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

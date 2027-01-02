# Raspberry Pi Pico 2

<img src="../../assets/boards/pico2.png" alt="Pinout of the Raspberry Pi Pico 2" width="420">

| | |
|---|---|
| `--board` | `pico2` |
| MCU | [RP2350](../mcu/rp2350.md) |
| Clock after reset | 150 MHz |
| Documents | [Datasheet](https://datasheets.raspberrypi.com/pico/pico-2-datasheet.pdf) |
| Related boards | [Raspberry Pi Pico and Pico 2](raspberry-pi.md) |

## Parts of the board

<!-- support:begin board:pico2 -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | GPIO25 |
| UART 0 | ✅ | UART0, on the pins that the firmware selects |
| UART 1 | ✅ | UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](../connecting.md#usb-serial-port). Firmware reads VBUS on GPIO24. [What is missing](../mcu/raspberry-pi.md#usb-device) |
| Flash chip | ✅ | 4 MB Winbond W25Q32RV, with the busy times and the SFDP table of the W25Q32JV |
| BOOTSEL button | ✅ | Firmware can read it, and holding it during a reset starts [BOOTSEL mode](../mcu/raspberry-pi.md#usb-boot) |
| RUN pin | ✅ | Resets the chip, and stops it while it is [held low](raspberry-pi.md#run-3v3_en-and-vsys) |
| VSYS measurement | ✅ | ADC channel 3 (GPIO29) reads a third of VSYS, 4.7 V unless [set](raspberry-pi.md#run-3v3_en-and-vsys) |
| Regulator | ✅ | [3V3_EN low](raspberry-pi.md#run-3v3_en-and-vsys) switches the chip off. The power-save pin (GPIO23) only changes the ripple of the supply, and the supply of mimop has none |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

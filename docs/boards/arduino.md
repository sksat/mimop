# Arduino UNO and Nano

Both boards carry the ATmega328P with a 16 MHz clock. They differ in the package of the chip
and in the USB serial converter.

| Board | `--board` | MCU |
|---|---|---|
| [Arduino UNO](arduino-uno.md) | `arduino-uno` | [ATmega328P](../mcu/atmega328p.md) |
| [Arduino Nano](arduino-nano.md) | `arduino-nano` | [ATmega328P](../mcu/atmega328p.md) |

## Parts of the boards

<!-- support:begin boards:arduino-uno,arduino-nano -->
| Part | [Arduino UNO](arduino-uno.md) | [Arduino Nano](arduino-nano.md) |
|---|:-:|:-:|
| LED `L` | ✅ | ✅ |
| Reset button | ✅ | ✅ |
| UART 0 | ✅ | ✅ |
| USB serial converter | 🟡 | 🟡 |
| Bootloader | ❌ | ❌ |
| AREF pin | ✅ | ✅ |
| 5V pin | ✅ | ✅ |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this board

# Arduino Nano

The ATmega328P of this board comes in a 32-pin package (VQFN32). A6 and A7 are the two
ADC inputs that the 28-pin chip of the UNO does not have. They have no digital function.

<img src="../../assets/boards/arduino-nano.png" alt="Pinout of the Arduino Nano" width="420">

| | |
|---|---|
| `--board` | `arduino-nano` |
| MCU | [ATmega328P](../mcu/atmega328p.md) |
| Clock after reset | 16 MHz |
| Documents | [Product page](https://docs.arduino.cc/hardware/nano/), [datasheet](https://docs.arduino.cc/resources/datasheets/A000005-datasheet.pdf) |
| Related boards | [Arduino UNO and Nano](arduino.md) |

## Parts of the board

<!-- support:begin board:arduino-nano -->
| Part | | Details |
|---|:-:|---|
| LED `L` | ✅ | D13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART0 on D0 (RX) and D1 (TX) |
| USB serial converter | 🟡 | FT232RL. Serial data passes through. Opening the port does not reset the board, and the TX and RX LEDs stay dark |
| Bootloader | ❌ | A sketch starts at address 0. The [fuse options](../mcu/atmega328p.md#fuses-and-the-boot-section) can select the boot section for a bootloader of your own |
| AREF pin | ✅ | External reference for the ADC. Scenarios and `--input` files set its voltage with `adc = "AREF"` |
| 5V pin | ✅ | Supply of the chip. `adc = "VCC"` [lowers it](../mcu/atmega328p.md#supply-voltage-and-oscillator), for a brown-out reset for example |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

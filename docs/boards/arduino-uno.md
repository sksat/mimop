# Arduino UNO

<img src="../../assets/boards/arduino-uno.png" alt="Pinout of the Arduino UNO" width="420">

| | |
|---|---|
| `--board` | `arduino-uno` |
| MCU | [ATmega328P](../mcu/atmega328p.md) |
| Clock after reset | 16 MHz |
| Documents | [Product page](https://docs.arduino.cc/hardware/uno-rev3/), [datasheet](https://docs.arduino.cc/resources/datasheets/A000066-datasheet.pdf) |
| Related boards | [Arduino UNO and Nano](arduino.md) |

## Parts of the board

<!-- support:begin board:arduino-uno -->
| Part | | Details |
|---|:-:|---|
| LED `L` | ✅ | D13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART0 on D0 (RX) and D1 (TX) |
| USB serial converter | 🟡 | ATmega16U2. Serial data passes through. Opening the port does not reset the board, and the TX and RX LEDs stay dark |
| Bootloader | ❌ | A sketch starts at address 0. The [fuse options](../mcu/atmega328p.md#fuses-and-the-boot-section) can select the boot section for a bootloader of your own |
| AREF pin | ✅ | External reference for the ADC. Scenarios and `--input` files set its voltage with `adc = "AREF"` |
| 5V pin | ✅ | Supply of the chip. `adc = "VCC"` [lowers it](../mcu/atmega328p.md#supply-voltage-and-oscillator), for a brown-out reset for example |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

# ST Nucleo-F446RE

The pinout is that of the Nucleo-F411RE:

<img src="../../assets/boards/nucleo-f411re.png" alt="Pinout of the Nucleo-F411RE" width="560">

| | |
|---|---|
| `--board` | `nucleo-f446re` |
| MCU | [STM32F446](../mcu/stm32f446.md) |
| Clock after reset | 16 MHz |
| Documents | [User manual UM1724](https://www.st.com/resource/en/user_manual/um1724-stm32-nucleo64-boards-mb1136-stmicroelectronics.pdf) |
| Related boards | [ST Nucleo-64](nucleo-64.md) |

## Parts of the board

<!-- support:begin board:nucleo-f446re -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | LD2 on PA5 |
| User button | ✅ | B1 on PC13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART2 on PA2 and PA3, connected to the ST-LINK virtual COM port |
| 8 MHz clock from the ST-LINK | ✅ | On by default. `--st-link-mco off` disconnects it |
| 32.768 kHz crystal | ✅ | |
| BOOT0 pin | ❌ | The chip starts from its flash |
| SWO | ❌ | PB3 |
| Communication and power LEDs | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## USB

The board has no USB connector of the MCU. Rust tests can
[wire PA11 and PA12](../connecting.md#usb-serial-port).

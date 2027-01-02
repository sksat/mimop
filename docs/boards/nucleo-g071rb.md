# ST Nucleo-G071RB

<img src="../../assets/boards/nucleo-g071rb.png" alt="Pinout of the Nucleo-G071RB" width="560">

| | |
|---|---|
| `--board` | `nucleo-g071rb` |
| MCU | [STM32G071](../mcu/stm32g071.md) |
| Clock after reset | 16 MHz |
| Documents | [User manual UM2324](https://www.st.com/resource/en/user_manual/um2324-stm32-nucleo64-boards-mb1360-stmicroelectronics.pdf) |
| Related boards | [ST Nucleo-64](nucleo-64.md) |

## Parts of the board

<!-- support:begin board:nucleo-g071rb -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | LD4 on PA5 |
| User button | ✅ | B1 on PC13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART2 on PA2 and PA3, connected to the ST-LINK virtual COM port |
| 8 MHz clock from the ST-LINK | ❌ | Cannot be connected |
| 32.768 kHz crystal | ✅ | |
| BOOT0 pin | ❌ | The chip starts from its flash |
| Communication and power LEDs | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

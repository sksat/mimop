# Blue Pill

<img src="../../assets/boards/blue-pill.png" alt="Pinout of the Blue Pill" width="420">

| | |
|---|---|
| `--board` | `blue-pill` |
| MCU | [STM32F103](../mcu/stm32f103.md) |
| Clock after reset | 8 MHz |
| Documents | [STM32-base](https://stm32-base.org/boards/STM32F103C8T6-Blue-Pill.html) (the board has no manufacturer documentation) |

## Parts of the board

<!-- support:begin board:blue-pill -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | PC13, active low |
| Reset button | ✅ | |
| UART 0 | ✅ | USART1 on PA9 and PA10 |
| UART 1, UART 2 | ✅ | USART2 on PA2 and PA3, USART3 on PB10 and PB11 |
| USB | ✅ | [Serial port of the firmware](../connecting.md#usb-serial-port). The pull-up is fixed: firmware disconnects by driving PA12 low |
| Crystals | ✅ | 8 MHz and 32.768 kHz |
| BOOT0 and BOOT1 jumpers | ❌ | The chip always starts from its flash |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

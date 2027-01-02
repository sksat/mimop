# ST Nucleo-64

These boards carry an STM32 in a 64-pin package. Their Arduino connectors and the serial port
to the ST-LINK are the same.

| Board | `--board` | MCU |
|---|---|---|
| [ST Nucleo-G071RB](nucleo-g071rb.md) | `nucleo-g071rb` | [STM32G071](../mcu/stm32g071.md) |
| [ST Nucleo-F411RE](nucleo-f411re.md) | `nucleo-f411re` | [STM32F411](../mcu/stm32f411.md) |
| [ST Nucleo-F446RE](nucleo-f446re.md) | `nucleo-f446re` | [STM32F446](../mcu/stm32f446.md) |
| [ST Nucleo-L476RG](nucleo-l476rg.md) | `nucleo-l476rg` | [STM32L476](../mcu/stm32l476.md) |

## Parts of the boards

<!-- support:begin boards:nucleo-g071rb,nucleo-f411re,nucleo-f446re,nucleo-l476rg -->
| Part | [Nucleo-G071RB](nucleo-g071rb.md) | [Nucleo-F411RE](nucleo-f411re.md) | [Nucleo-F446RE](nucleo-f446re.md) | [Nucleo-L476RG](nucleo-l476rg.md) |
|---|:-:|:-:|:-:|:-:|
| LED | ✅ | ✅ | ✅ | ✅ |
| User button | ✅ | ✅ | ✅ | ✅ |
| Reset button | ✅ | ✅ | ✅ | ✅ |
| UART 0 | ✅ | ✅ | ✅ | ✅ |
| 8 MHz clock from the ST-LINK | ❌ | ✅ | ✅ | 🟡 |
| 32.768 kHz crystal | ✅ | ✅ | ✅ | ✅ |
| BOOT0 pin | ❌ | ❌ | ❌ | ❌ |
| Communication and power LEDs | ❌ | ❌ | ❌ | ❌ |
| SWO | · | ❌ | ❌ | ❌ |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this board

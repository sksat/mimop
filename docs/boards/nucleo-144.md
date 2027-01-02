# ST Nucleo-144

The two boards differ only in the MCU: the STM32H753 adds the encryption and hash units.

| Board | `--board` | MCU |
|---|---|---|
| [ST Nucleo-H743ZI2](nucleo-h743zi2.md) | `nucleo-h743zi2` | [STM32H743](../mcu/stm32h743.md) |
| [ST Nucleo-H753ZI](nucleo-h753zi.md) | `nucleo-h753zi` | [STM32H753](../mcu/stm32h743.md) |

## Pinouts

| [Nucleo-H743ZI2](nucleo-h743zi2.md) | [Nucleo-H753ZI](nucleo-h753zi.md) |
|:-:|:-:|
| [<img src="../../assets/boards/nucleo-h743zi2.png" alt="Pinout of the Nucleo-H743ZI2" width="320">](nucleo-h743zi2.md) | [<img src="../../assets/boards/nucleo-h743zi2.png" alt="Pinout of the Nucleo-H753ZI" width="320">](nucleo-h753zi.md) |

## Parts of the boards

<!-- support:begin boards:nucleo-h743zi2,nucleo-h753zi -->
| Part | [Nucleo-H743ZI2](nucleo-h743zi2.md) | [Nucleo-H753ZI](nucleo-h753zi.md) |
|---|:-:|:-:|
| LED | ✅ | ✅ |
| User button | ✅ | ✅ |
| Reset button | ✅ | ✅ |
| UART 0 | ✅ | ✅ |
| Ethernet | ✅ | ✅ |
| Ethernet connector LEDs | ❌ | ❌ |
| USB | 🟡 | 🟡 |
| 8 MHz clock from the ST-LINK | ✅ | ✅ |
| 32.768 kHz crystal | ✅ | ✅ |
| BOOT0 pin | ❌ | ❌ |
| SWO | ❌ | ❌ |
| Communication, power and USB fault LEDs | ❌ | ❌ |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this board

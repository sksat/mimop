# ST Nucleo-H753ZI

The pinout is that of the Nucleo-H743ZI2:

<img src="../../assets/boards/nucleo-h743zi2.png" alt="Pinout of the Nucleo-H743ZI2" width="420">

| | |
|---|---|
| `--board` | `nucleo-h753zi` |
| MCU | [STM32H753](../mcu/stm32h743.md) |
| Clock after reset | 64 MHz |
| Documents | [User manual UM2407](https://www.st.com/resource/en/user_manual/um2407-stm32h7-nucleo144-boards-mb1364-stmicroelectronics.pdf) |
| Related boards | [ST Nucleo-144](nucleo-144.md) |

## Parts of the board

<!-- support:begin board:nucleo-h753zi -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | LD1 on PB0, LD2 on PE1, LD3 on PB14 |
| User button | ✅ | B1 on PC13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART3 on PD8 and PD9, connected to the ST-LINK virtual COM port |
| Ethernet | ✅ | LAN8742A PHY on RMII. [Connect it with `--ethernet`](../connecting.md#ethernet) |
| Ethernet connector LEDs | ❌ | |
| USB | 🟡 | Connector CN13. [Serial port of the firmware](../connecting.md#usb-serial-port). Firmware cannot switch or measure VBUS (PD10, PG7, PA9), and the connector does not act as a host |
| 8 MHz clock from the ST-LINK | ✅ | `--st-link-mco off` disconnects it |
| 32.768 kHz crystal | ✅ | |
| BOOT0 pin | ❌ | The chip starts from its flash |
| SWO | ❌ | PB3 |
| Communication, power and USB fault LEDs | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## Solder bridges

The default configuration
closes SB35 and opens SB33, so D11 and D22 share PB5. The SB33 configuration
routes D11 to PA7. The built-in runner uses the default configuration.

## Analog pins

DAC channels 1 and 2 can drive PA4 and PA5 (ADC1/2 inputs 18 and 19),
ADC2 inputs 16 and 17 internally, or both. Select the route in `DAC_MCR`.
The [board notes](../../board/nucleo-h743zi2/README.md#analog-inputs) list the channel
numbers of the analog inputs.

## RAM errors

In Rust tests, `report_ram_error` reports a single or double error to
[RAMECC](../mcu/stm32h743.md#ram-errors) without changing RAM.

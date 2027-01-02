# Seeed Studio XIAO CH32X035

<img src="../../assets/boards/xiao-ch32x035.png" alt="Pinout of the XIAO CH32X035" width="420">

| | |
|---|---|
| `--board` | `xiao-ch32x035` |
| MCU | [CH32X035](../mcu/ch32x035.md) |
| Clock after reset | 8 MHz |
| Documents | [Seeed Studio wiki](https://wiki.seeedstudio.com/xiao-ch32x035-getting-started/) |
| Related boards | [Seeed Studio XIAO](xiao.md) |

## Parts of the board

<!-- support:begin board:xiao-ch32x035 -->
| Part | | Details |
|---|:-:|---|
| LED | ✅ | PA4, active low |
| RGB LED (WS2812) | ✅ | Data on PB8 |
| R button | 🟡 | Pulls PB12 low. It does not start the TinyUF2 boot loader |
| B button | 🟡 | Pulls the USB D+ line (PC17) high. It does not start the USB boot loader of the chip |
| UART 0 | ✅ | USART1 on D6 (TX, PB10) and D7 (RX, PB11) |
| USB | ✅ | [Serial port of the firmware](../connecting.md#usb-serial-port) |
| Battery voltage | ✅ | Give the battery voltage as ADC channel 10. Firmware reads 62 % of it while PB9 is high |
| Battery charger and its LED | ❌ | |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## Pin numbers

`--input` and scenarios take pad names, D0–D17, or a number: PA0 is 0, PB0 is 16 and
PC0 is 32. The pads behind D0–D17 are:

| D0–D3 | D4, D5 | D6, D7 | D8–D10 | D11 | D12–D14 | D15 | D16, D17 |
|---|---|---|---|---|---|---|---|
| PA0–PA3 | PC19, PC18 | PB10, PB11 | PA5–PA7 | PC3 | PB0, PB3, PB4 | PB1 and PB5 | PB6, PB7 |

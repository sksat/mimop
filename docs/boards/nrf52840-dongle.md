# nRF52840 Dongle (PCA10059)

A USB stick with the nRF52840. It has no debugger on the board.

<img src="../../assets/boards/nrf52840-dongle.png" alt="Pinout of the nRF52840 Dongle" width="420">

| | |
|---|---|
| `--board` | `nrf52840-dongle` |
| MCU | [nRF52840](../mcu/nrf52840.md) |
| Clock after reset | 64 MHz |
| Documents | [User guide](https://docs.nordicsemi.com/bundle/ug_nrf52840_dongle/page/UG/nrf52840_Dongle/intro.html) |

## Parts of the board

<!-- support:begin board:nrf52840-dongle -->
| Part | | Details |
|---|:-:|---|
| LD1 | ✅ | Green LED on P0.06, active low |
| LD2 | ✅ | Red on P0.08, green on P1.09 and blue on P0.12; all channels are active low |
| User button | ✅ | SW1 on P1.06, active low with an internal pull-up |
| Reset button | ✅ | SW2 on P0.18, active low |
| USB | ✅ | USB is connected directly to the nRF52840. The board has no USB-UART debugger bridge. |
| VDD OUT | ✅ | USB VBUS supplies VDDH. REGOUT0 selects VDD; its reset value produces 1.8 V in the model. |
| Factory USB DFU bootloader | ❌ | The factory bootloader is not included. mimop starts the application directly. |
| MBR | ❌ | The MBR is not included. An application linked at 0x1000 starts from the vectors there and receives its exceptions, as if the MBR forwarded them. Calls to the MBR (SVC) do not work. |
| GDB and probe-rs | ✅ | Use the nRF52840 chip name shown in the [debugging guide](../debugging.md). |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## Pads

The USB-A plug is at the top of the board. The antenna is at the opposite end.
The board exposes the following pads along its long edges.

| Position from the USB plug | Left edge | Right edge |
|---:|---|---|
| 1 | P0.13 | VBUS |
| 2 | P0.15 | VDD OUT |
| 3 | P0.17 | GND |
| 4 | P0.20 | P0.31 |
| 5 | P0.22 | P0.29 |
| 6 | P0.24 | P0.02 |
| 7 | P1.00 | P1.15 |
| 8 | P0.09 | P1.13 |
| 9 | P0.10 | P1.10 |
| 10 | GND | GND |

## Supply and clocks

The board uses 32 MHz and 32.768 kHz crystals. The model supplies a fixed 5.0 V
to VDDH. It does not model USB supply variation, board voltage drop, regulator
load or regulator ramp behavior.

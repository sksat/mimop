# Boards

Pinouts of the emulated boards, and how much of the hardware around the MCU mimop
emulates: LEDs, buttons, flash chips, connectors, clocks and measured voltages. The
pictures are the ones of the browser version. What is inside the chip is listed in
[MCU support](mcu.md). The [debugging guide](debugging.md) lists commands for every
board. Use avr-gdb for the UNO and the Nano. On Pico 2 and XIAO RP2350, load a RISC-V ELF to
select Hazard3. The nRF52840 boards use the same probe-rs chip name.

| Board | `--board` | MCU | Clock after reset |
|---|---|---|---|
| [Arduino UNO](#arduino-uno) | `arduino-uno` | ATmega328P | 16 MHz |
| [Arduino Nano](#arduino-nano) | `arduino-nano` | ATmega328P | 16 MHz |
| [Raspberry Pi Pico](#raspberry-pi-pico) | `pico` | RP2040 | 125 MHz |
| [Raspberry Pi Pico 2](#raspberry-pi-pico-2) | `pico2` | RP2350 | 150 MHz |
| [Seeed Studio XIAO RP2040](#seeed-studio-xiao-rp2040) | `xiao-rp2040` | RP2040 | 125 MHz |
| [Seeed Studio XIAO RP2350](#seeed-studio-xiao-rp2350) | `xiao-rp2350` | RP2350 | 150 MHz |
| [Seeed Studio XIAO CH32X035](#seeed-studio-xiao-ch32x035) | `xiao-ch32x035` | CH32X035 | 8 MHz |
| [Seeed Studio XIAO nRF52840](#seeed-studio-xiao-nrf52840) | `xiao-nrf52840` | nRF52840 | 64 MHz |
| [Blue Pill](#blue-pill) | `blue-pill` | STM32F103 | 8 MHz |
| [ST Nucleo-G071RB](#nucleo-64) | `nucleo-g071rb` | STM32G071 | 16 MHz |
| [ST Nucleo-F411RE](#nucleo-64) | `nucleo-f411re` | STM32F411 | 16 MHz |
| [ST Nucleo-F446RE](#nucleo-64) | `nucleo-f446re` | STM32F446 | 16 MHz |
| [ST Nucleo-L476RG](#nucleo-64) | `nucleo-l476rg` | STM32L476 | 4 MHz |
| [ST Nucleo-H743ZI2](#nucleo-144) | `nucleo-h743zi2` | STM32H743 | 64 MHz |
| [ST Nucleo-H753ZI](#nucleo-144) | `nucleo-h753zi` | STM32H753 | 64 MHz |
| [Nordic nRF52840 DK](#nordic-nrf52840-dk) | `nrf52840-dk` | nRF52840 | 64 MHz |
| [nRF52840 Dongle (PCA10059)](#nrf52840-dongle-pca10059) | `nrf52840-dongle` | nRF52840 | 64 MHz |

"UART 0", "UART 1" and so on are the numbers used by options such as `--uart` and by
scenarios. An LED or button described as active low is on when its pin is low.

✅ emulated, 🟡 partly emulated, ❌ not emulated yet

## Arduino UNO

<img src="../assets/boards/arduino-uno.png" alt="Pinout of the Arduino UNO" width="420">

| Part | | Details |
|---|---|---|
| LED `L` | ✅ | D13 |
| RESET button | ✅ | |
| UART 0 | ✅ | USART0 on D0 (RX) and D1 (TX) |
| USB serial converter (ATmega16U2) | 🟡 | Serial data passes through. Opening the port does not reset the board, and the TX and RX LEDs stay dark |
| Bootloader | ❌ | A sketch starts at address 0. The [fuse options](mcu.md#atmega328p) can select the boot section for a bootloader of your own |
| AREF pin | ❌ | The ADC reference is always 5 V |

## Arduino Nano

<img src="../assets/boards/arduino-nano.png" alt="Pinout of the Arduino Nano" width="420">

The ATmega328P of this board comes in a 32-pin package (VQFN32). A6 and A7 are the two
ADC inputs that the 28-pin chip of the UNO does not have. They have no digital function.

| Part | | Details |
|---|---|---|
| LED `L` | ✅ | D13 |
| Reset button | ✅ | |
| UART 0 | ✅ | USART0 on D0 (RX) and D1 (TX) |
| USB serial converter (FT232RL) | 🟡 | Serial data passes through. Opening the port does not reset the board, and the TX and RX LEDs stay dark |
| Bootloader | ❌ | A sketch starts at address 0. The [fuse options](mcu.md#atmega328p) can select the boot section for a bootloader of your own |
| AREF pin | ❌ | The ADC reference is always 5 V |

## Raspberry Pi Pico

<img src="../assets/boards/pico.png" alt="Pinout of the Raspberry Pi Pico" width="420">

| Part | | Details |
|---|---|---|
| LED | ✅ | GPIO25 |
| UART 0, UART 1 | ✅ | UART0 and UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](connecting.md#usb-serial-port). Firmware reads VBUS on GPIO24. [What is missing](mcu.md#usb-device) |
| Flash | ✅ | 2 MB Winbond W25Q16JV |
| BOOTSEL button | ✅ | Firmware can read it, and holding it during a reset starts [BOOTSEL mode](mcu.md#usb-boot) |
| RUN pin | ✅ | Resets the chip, and stops it while it is [held low](#run-3v3_en-and-vsys) |
| VSYS measurement | ✅ | ADC channel 3 (GPIO29) reads a third of VSYS, 4.7 V unless [set](#run-3v3_en-and-vsys) |
| Regulator | ✅ | [3V3_EN low](#run-3v3_en-and-vsys) switches the chip off. The power-save pin (GPIO23) only changes the ripple of the supply, and the supply of mimop has none |

## Raspberry Pi Pico 2

<img src="../assets/boards/pico2.png" alt="Pinout of the Raspberry Pi Pico 2" width="420">

| Part | | Details |
|---|---|---|
| LED | ✅ | GPIO25 |
| UART 0, UART 1 | ✅ | UART0 and UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](connecting.md#usb-serial-port). Firmware reads VBUS on GPIO24. [What is missing](mcu.md#usb-device) |
| Flash | ✅ | 4 MB Winbond W25Q32RV, with the busy times and the SFDP table of the W25Q32JV |
| BOOTSEL button | ✅ | Firmware can read it, and holding it during a reset starts [BOOTSEL mode](mcu.md#usb-boot) |
| RUN pin | ✅ | Resets the chip, and stops it while it is [held low](#run-3v3_en-and-vsys) |
| VSYS measurement | ✅ | ADC channel 3 (GPIO29) reads a third of VSYS, 4.7 V unless [set](#run-3v3_en-and-vsys) |
| Regulator | ✅ | [3V3_EN low](#run-3v3_en-and-vsys) switches the chip off. The power-save pin (GPIO23) only changes the ripple of the supply, and the supply of mimop has none |

### RUN, 3V3_EN and VSYS

These pins of the Pico and the Pico 2 are not GPIOs. In the browser, click RUN or 3V3_EN to hold it
low, and click it again to release it. Click VSYS to set the voltage at GPIO29, a third of VSYS.
In a file for [`--input`](testing.md#timed-input) and in scenarios, the pins are the buttons `run` and
`3v3_en`, and the voltage is that of VSYS itself:

```toml
[[event]]
t = "10ms"
adc = "VSYS"
volts = 3.6

[[event]]
t = "20ms"
button = "3v3_en"
pressed = true
```

```ts
s.adc("VSYS").volts(3.6);
s.button("3v3_en").press();
```

While RUN is low, the chip is in reset and keeps its SRAM. While 3V3_EN is low, the chip has no power and
loses its SRAM, and firmware that was loaded into SRAM with it. The chip starts when both pins are
released. `run` also exists on the XIAO RP2040 and XIAO RP2350, as their RESET button.

## Seeed Studio XIAO RP2040

<img src="../assets/boards/xiao-rp2040.png" alt="Pinout of the XIAO RP2040" width="420">

| Part | | Details |
|---|---|---|
| LEDs | ✅ | red GPIO17, green GPIO16, blue GPIO25, all active low |
| RGB LED (WS2812) | ✅ | Data on GPIO12. It has power while GPIO11 is high |
| UART 0, UART 1 | ✅ | UART0 and UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](connecting.md#usb-serial-port). [What is missing](mcu.md#usb-device) |
| Flash | ✅ | 2 MB GigaDevice GD25Q16C |
| BOOT button | ✅ | Firmware can read it, and holding it during a reset starts [BOOTSEL mode](mcu.md#usb-boot) |
| RESET button | ✅ | |

## Seeed Studio XIAO RP2350

<img src="../assets/boards/xiao-rp2350.png" alt="Pinout of the XIAO RP2350" width="420">

| Part | | Details |
|---|---|---|
| LED | ✅ | yellow GPIO25, active low |
| RGB LED (WS2812) | ✅ | Data on GPIO22. It has power while GPIO23 is high |
| UART 0, UART 1 | ✅ | UART0 and UART1, on the pins that the firmware selects |
| USB | 🟡 | [Serial port of the firmware](connecting.md#usb-serial-port). [What is missing](mcu.md#usb-device) |
| Flash | ✅ | 2 MB Puya P25Q16H |
| BOOT button | ✅ | Firmware can read it, and holding it during a reset starts [BOOTSEL mode](mcu.md#usb-boot) |
| RESET button | ✅ | |
| Battery voltage (GPIO29, switched by GPIO19) | ❌ | |
| Battery charger and its LED | ❌ | |

## Seeed Studio XIAO CH32X035

<img src="../assets/boards/xiao-ch32x035.png" alt="Pinout of the XIAO CH32X035" width="420">

| Part | | Details |
|---|---|---|
| LED | ✅ | PA4, active low |
| RGB LED (WS2812) | ✅ | Data on PB8 |
| R button | 🟡 | Pulls PB12 low. It does not start the TinyUF2 boot loader |
| B button | 🟡 | Pulls the USB D+ line (PC17) high. It does not start the USB boot loader of the chip |
| UART 0 | ✅ | USART1 on D6 (TX, PB10) and D7 (RX, PB11) |
| USB | ✅ | [Serial port of the firmware](connecting.md#usb-serial-port) |
| Battery voltage | ✅ | Give the battery voltage as ADC channel 10. Firmware reads 62 % of it while PB9 is high |
| Battery charger and its LED | ❌ | |

`--input` and scenarios take pad names, D0–D17, or a number: PA0 is 0, PB0 is 16 and
PC0 is 32. The pads behind D0–D17 are:

| D0–D3 | D4, D5 | D6, D7 | D8–D10 | D11 | D12–D14 | D15 | D16, D17 |
|---|---|---|---|---|---|---|---|
| PA0–PA3 | PC19, PC18 | PB10, PB11 | PA5–PA7 | PC3 | PB0, PB3, PB4 | PB1 and PB5 | PB6, PB7 |

## Seeed Studio XIAO nRF52840

<img src="../assets/boards/xiao-nrf52840.png" alt="Pinout of the XIAO nRF52840" width="420">

| Part | | Details |
|---|---|---|
| LEDs | ✅ | red P0.26, green P0.30, blue P0.06, all active low |
| UART 0 | ✅ | UART0 or UARTE0, TX D6, RX D7 |
| UART 1 | ✅ | UARTE1 |
| USB | ✅ | [Serial port of the firmware](connecting.md#usb-serial-port) |
| QSPI flash | ✅ | 2 MB Puya P25Q16H |
| [SPI and I2C targets](connecting.md#nrf52840-serial-wiring) | ✅ | SPIS0–2 and TWIS0–1 |
| RESET button | ✅ | |
| NFC antenna pads | ✅ | P0.09 and P0.10 |
| Battery voltage (P0.31, switched by P0.14) | ❌ | ADC input 7 reads the voltage given with `--input` |
| Battery charger and its LED | ❌ | |
| UF2 boot loader | ❌ | |
| Motion sensor and microphone of the Sense version | ❌ | |

D0–D10 are P0.02, P0.03, P0.28, P0.29, P0.04, P0.05, P1.11, P1.12, P1.13, P1.14 and
P1.15. `--input` numbers P0.00–P0.31 as 0–31 and P1.00–P1.15 as 32–47; VCD signals are
also named `P1_15`.

## Blue Pill

<img src="../assets/boards/blue-pill.png" alt="Pinout of the Blue Pill" width="420">

| Part | | Details |
|---|---|---|
| LED | ✅ | PC13, active low |
| RESET button | ✅ | |
| UART 0 | ✅ | USART1 on PA9 and PA10 |
| UART 1, UART 2 | ✅ | USART2 on PA2 and PA3, USART3 on PB10 and PB11 |
| USB | ✅ | [Serial port of the firmware](connecting.md#usb-serial-port). The pull-up is fixed: firmware disconnects by driving PA12 low |
| Crystals | ✅ | 8 MHz and 32.768 kHz |
| BOOT0 and BOOT1 jumpers | ❌ | The chip always starts from its flash |

## Nucleo-64

Nucleo-F411RE. The F446RE has the same pinout. The L476RG differs in one pin: its CN10
pin 18 is PB11.

<img src="../assets/boards/nucleo-f411re.png" alt="Pinout of the Nucleo-F411RE" width="560">

Nucleo-G071RB:

<img src="../assets/boards/nucleo-g071rb.png" alt="Pinout of the Nucleo-G071RB" width="560">

| Part | | Details |
|---|---|---|
| LED | ✅ | PA5 (LD2, on the G071RB LD4) |
| User button | ✅ | B1 on PC13 |
| RESET button | ✅ | |
| UART 0 | ✅ | USART2 on PA2 and PA3, connected to the ST-LINK virtual COM port |
| 8 MHz clock from the ST-LINK | 🟡 | F411RE and F446RE: on, `--st-link-mco off` disconnects it. L476RG: on by default, although the board does not connect it. G071RB: cannot be connected |
| 32.768 kHz crystal | ✅ | |
| BOOT0 pin | ❌ | The chip starts from its flash |
| SWO (PB3) | ❌ | F411RE, F446RE and L476RG |
| Communication and power LEDs | ❌ | |

These boards have no USB connector of the MCU. Rust tests can
[wire PA11 and PA12](connecting.md#usb-serial-port) on F411RE, F446RE and L476RG.

## Nucleo-144

The Nucleo-H743ZI2 and H753ZI have the same pinout. The default configuration
closes SB35 and opens SB33, so D11 and D22 share PB5. The SB33 configuration
routes D11 to PA7. The built-in runner uses the default configuration.

<img src="../assets/boards/nucleo-h743zi2.png" alt="Pinout of the Nucleo-H743ZI2" width="420">

| Part | | Details |
|---|---|---|
| LEDs | ✅ | LD1 on PB0, LD2 on PE1, LD3 on PB14 |
| User button | ✅ | B1 on PC13 |
| RESET button | ✅ | |
| UART 0 | ✅ | USART3 on PD8 and PD9, connected to the ST-LINK virtual COM port |
| Ethernet | ✅ | LAN8742A PHY on RMII. [Connect it with `--ethernet`](connecting.md#ethernet) |
| Ethernet connector LEDs | ❌ | |
| USB (CN13) | 🟡 | [Serial port of the firmware](connecting.md#usb-serial-port). Firmware cannot switch or measure VBUS (PD10, PG7, PA9), and the connector does not act as a host |
| 8 MHz clock from the ST-LINK | ✅ | `--st-link-mco off` disconnects it |
| 32.768 kHz crystal | ✅ | |
| BOOT0 pin | ❌ | The chip starts from its flash |
| SWO (PB3) | ❌ | |
| Communication, power and USB fault LEDs | ❌ | |

DAC channels 1 and 2 can drive PA4 and PA5 (ADC1/2 inputs 18 and 19),
ADC2 inputs 16 and 17 internally, or both. Select the route in `DAC_MCR`.
In Rust tests, `report_ram_error` on either board reports a single or double
error to RAMECC without changing RAM.

The [board notes](../board/nucleo-h743zi2/README.md#analog-inputs) list the channel
numbers of the analog inputs.

## Nordic nRF52840 DK

<img src="../assets/boards/nrf52840-dk.png" alt="Pinout of the nRF52840 DK" width="420">

| Part | | Details |
|---|---|---|
| LEDs | ✅ | LED1–LED4 on P0.13–P0.16, active low |
| Buttons | ✅ | B1–B4 on P0.11, P0.12, P0.24 and P0.25, active low |
| RESET button | ✅ | |
| UART 0 | 🟡 | UART0 or UARTE0 on the virtual COM port, TX P0.06, RX P0.08. The port ignores RTS (P0.05) and CTS (P0.07) |
| UART 1 | ✅ | UARTE1. The board does not connect it to the virtual COM port |
| USB | ✅ | [Serial port of the firmware](connecting.md#usb-serial-port) |
| QSPI flash | ✅ | 8 MB Macronix MX25R6435F |
| [SPI and I2C targets](connecting.md#nrf52840-serial-wiring) | ✅ | SPIS0–2 and TWIS0–1 |
| NFC antenna connector | ✅ | P0.09 and P0.10 |
| Trace connector | 🟡 | SWO on P1.00. [Parallel trace is missing](mcu.md#nrf52840) |

Pins are numbered as on the XIAO nRF52840.

## nRF52840 Dongle (PCA10059)

<img src="../assets/boards/nrf52840-dongle.png" alt="Pinout of the nRF52840 Dongle" width="420">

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

| Part | Status | Details |
|---|:-:|---|
| LD1 | ✅ | Green LED on P0.06, active low |
| LD2 | ✅ | Red on P0.08, green on P1.09 and blue on P0.12; all channels are active low |
| SW1 | ✅ | User button on P1.06, active low with an internal pull-up |
| SW2 RESET | ✅ | Reset button on P0.18, active low |
| Native USB device | ✅ | USB is connected directly to the nRF52840. The board has no USB-UART debugger bridge. |
| VDD OUT | ✅ | USB VBUS supplies VDDH. REGOUT0 selects VDD; its reset value produces 1.8 V in the model. |
| Factory USB DFU bootloader | ❌ | The factory bootloader is not included. mimop starts the application directly. |
| MBR | ❌ | The MBR is not included. An application linked at 0x1000 starts from the vectors there and receives its exceptions, as if the MBR forwarded them. Calls to the MBR (SVC) do not work. |
| GDB and probe-rs | ✅ | Use the nRF52840 chip name shown in the [debugging guide](debugging.md). |

The board uses 32 MHz and 32.768 kHz crystals. The model supplies a fixed 5.0 V
to VDDH. It does not model USB supply variation, board voltage drop, regulator
load or regulator ramp behavior.

## Define a custom board

A board that mimop does not include can be defined in a TOML file or in Rust. A TOML file needs
no compilation and covers pins, connectors, LEDs and buttons. Rust supports every MCU and boards
whose parts need their own behaviour.

### In a TOML file

Copy [board.toml](../examples/custom-board/board.toml) and change the signal names
and GPIO numbers to match your board. The example connects an active-high LED
to PB3 on an ATmega328P. Run these commands from the repository root with your
own firmware.

```sh
mimop run fw.elf --board ./examples/custom-board/board.toml --timeout 1s
mimop serve fw.elf --board ./examples/custom-board/board.toml
```

In a project, set `type = "./board.toml"` in `[[boards]]`. The path is relative to
`mimop.toml` and must stay inside the project. A Rust scenario can start the
same board with `mimop_cli::Cli::new().emulator("./board.toml")?`. Pass the
same file with `--board` when restoring a saved state. The file contents identify
the wiring, so even a change to a comment invalidates an old state.

The native runner accepts these MCU models. If you specify a clock or package, it
must match the model.

| `identity.mcu` | Package | External clock | Flash in bytes | GPIO numbers |
|---|---|---|---|---|
| `atmega328p` | PDIP28, TQFP32, VQFN32 | 16 MHz | 32768 | PB0–PB7 are 0–7, PC0–PC6 are 8–14 and PD0–PD7 are 15–22. ADC6 and ADC7 of the 32-lead packages are 23 and 24. |
| `rp2040` | QFN56 | 12 MHz | 65536 to 16777216 (2097152) | GP0–GP29 are 0–29. |
| `rp2350` | QFN60 | 12 MHz | 65536 to 16777216 (4194304) | GP0–GP29 are 0–29. |

The flash of an RP2040 or RP2350 board is a separate chip. Its size is a power of two,
and the value in parentheses is used when you leave it out. The chip identifies itself as
a Winbond W25Q. `jedec` chooses another one by the three bytes of its JEDEC ID. The first
byte is the maker, such as `0xc8` for GigaDevice or `0x85` for Puya, and the last byte has
to match the size:

```toml
[electrical]
flash = { bytes = 1_048_576, jedec = [0xc8, 0x40, 0x14] }
```

Save this complete file as `tiny.toml` and run
`mimop run fw.elf --board ./tiny.toml`. It uses the default RP2040 package,
clock and flash size. GP25 drives the LED.

```toml
version = 1

[identity]
id = "tiny"
name = "Tiny RP2040"
mcu = "rp2040"

[electrical]
aliases = { GP25 = ["LED"] }
leds = [{ signal = "LED" }]

[[connectors]]
id = "J1"
side = "left"
at = { x = 2, y = 4 }
pitch = 2.54
pins = ["GP0", "GP1", "GND", "3V3"]

[look]
size = { width = 20, height = 16 }
background = { kind = "outline", color = "#176b50" }
leds = [{ index = 0, color = "#ff8030", shape = "circle", at = { x = 12, y = 8 } }]
```

Choose a unique `identity.id`. The MCU supplies the pin names and GPIO numbers.
List any disconnected pins in `unused = ["GP23"]` under `[electrical]`.
Each key in `[electrical.aliases]` is the primary label. If the board prints
a different name, put the MCU pin first in the list. For example,
`D13 = ["PB5", "SCK"]` on an UNO gives all three names to one signal.
Names consist of letters, digits, `.`, `_`, `+` and `-`. Use exact spelling in the file.
Input names are case insensitive.

List `pins` in physical order. Positions start at 1 and count up. To count
down from 40, set `first = 40` and `reverse = true` on the connector.
Use `unnumbered = true` to hide the numbers. A token can be a rail such as
`GND`, a signal, or several names for the same signal such as `"D13/SCK"`.
Two contacts can refer to the same signal. For example, `"A4"` and `"SDA"`
can appear on different headers. Built-in artwork uses the rail or the last
function in the token for colour. Use a table for extra data, for example
`{ pin = "A4/SDA", color = "adc" }` or a custom `label`.

An entry in `electrical.leds` names a signal. Set `active_low = true` for an active-low LED. The pin must
be an output to light the LED. RP2040 also accepts three active-low channels in
red, green and blue order. On RP boards, `usb.vbus` names the signal that senses VBUS, and a
supply pin such as `{ pin = "VSYS", sense = { signal = "GP29", divider = 3, millivolts = 5000 } }`
connects an ADC pin through a divider. A pin `3V3_EN` switches the chip off when it is low.
On the ATmega328P the serial bridge uses USART0 on PD1 and PD0.

On RP boards, `pixel` describes WS2812 LEDs on the board:
`pixel = { data = "GP16", width = 5, height = 5, order = "rgb" }`. `width` and `height` default to 1 and
`order` to `"grb"`. If a pin switches their supply, name it with `power = "GP11"`: the LEDs are dark while
it is low. Scenarios read the colours with [`s.pixel`](connecting.md#ws2812-pixels).

Add up to four switches in `electrical.buttons`. Give each one a unique `name`,
a separate `signal`, and a `pressed_low` flag. Set `pull = "none"` and configure
the pull resistor in firmware. Releasing the switch stops driving the pin.
Use a Rust board for external pull resistors, other MCUs or components that
need their own behaviour.

### In Rust

Implement the `Wiring` trait of its MCU, for example
`mimop_stm32f4::Wiring` for an STM32F411, and register the board with the command line
interface with `Cli::new().board(Panel::ID, Board::<Panel>::new).run()`. The result is your
own mimop command with `--board panel`. The installed mimop binary keeps its own board list.

[The custom board example](../examples/custom-board/README.md) explains each step, lists the
crate for each MCU and shows how to test firmware on the board.

Run `custom-board run blink.elf --board panel --web`. Without artwork the browser groups the
reported GPIOs by port and draws the LEDs and buttons. To specify the layout, use
[panel.toml](../examples/custom-board/src/panel.toml) alongside the Rust source.

```rust
Cli::new().board(Panel::ID, Board::<Panel>::new)
    .view(include_str!("panel.toml"))
    .run()
```

### Draw the board

Use the same file format for either kind of board. When Rust supplies the wiring,
omit `[electrical]` and give the MCU and display name in `[identity]`. In `[look]`, set `size = { width = 32, height = 45 }`.
Distances are millimetres from the top left, increasing right and down. Use
`background = { kind = "outline", color = "#176b50" }` or set `kind = "image"`
and supply `data` as a base64 PNG or SVG data URL (up to 349524 base64 characters).
The whole file must fit in 512 KiB. Colours use six hexadecimal digits after #.

| Table | Fields |
| --- | --- |
| `[[connectors]]` | Give each header an `id` and set `side` to `left` or `right`. |
| `pins` | For a vertical row, set the first centre `at` and spacing `pitch` on the connector. For irregular spacing, give each pin its own centre, e.g. `{ pin = "GP0", at = { x = 2, y = 5 } }`. |
| `[[look.leds]]` | Set the zero-based `index`, `color`, `shape` (circle or square) and centre `at`. |
| `[[look.buttons]]` | Set the input `name` or use `RESET`. Supply the top left `at` and `size`. |
| `[[look.connectors]]` | Set `kind` to `usb` or `rj45` for a supported socket. Supply the top left `at` and `size`. |
| `[[look.uarts]]` | Choose a numeric `port` and an optional terminal `label`. |

Projects and links use the registered ID. Connect to a runner with that ID to open them.

Use `custom-board serve blink.elf --board panel` for editing components, running
TypeScript scenarios, opening projects and saving or restoring state. The live
`run --web` session keeps control of the firmware and wiring in the CLI.

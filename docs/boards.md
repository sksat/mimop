# Boards

Pins, LEDs, buttons and serial ports of the emulated boards. The pictures are the
ones of the browser version. What each chip supports is listed in
[MCU support](mcu.md). The [debugging guide](debugging.md) lists commands for every
board. Use avr-gdb for the UNO. On Pico 2 and XIAO RP2350, load a RISC-V ELF to
select Hazard3. Both nRF52840 boards use the same probe-rs chip name.

| Board | `--board` | MCU | Clock after reset |
|---|---|---|---|
| [Arduino UNO](#arduino-uno) | `arduino-uno` | ATmega328P | 16 MHz |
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

"UART 0", "UART 1" and so on are the numbers used by options such as `--uart` and by
scenarios. An LED or button described as active low is on when its pin is low.

## Arduino UNO

<img src="../assets/boards/arduino-uno.png" alt="Pinout of the Arduino UNO" width="420">

| | |
|---|---|
| LED | `L` on D13 |
| Button | RESET |
| UART 0 | USART0 on D0 (RX) and D1 (TX) |

A sketch starts at address 0, because mimop has no bootloader. See
[ATmega328P](mcu.md#atmega328p) for the fuse options.

## Raspberry Pi Pico

<img src="../assets/boards/pico.png" alt="Pinout of the Raspberry Pi Pico" width="420">

| | |
|---|---|
| LED | GPIO25 |
| UART 0, UART 1 | UART0 and UART1, on the pins that the firmware selects |
| USB | [Serial port of the firmware](connecting.md#usb-serial-port) |

## Raspberry Pi Pico 2

<img src="../assets/boards/pico2.png" alt="Pinout of the Raspberry Pi Pico 2" width="420">

LED, UARTs and USB are the same as on the Pico.

## Seeed Studio XIAO RP2040

<img src="../assets/boards/xiao-rp2040.png" alt="Pinout of the XIAO RP2040" width="420">

| | |
|---|---|
| LEDs | red GPIO17, green GPIO16, blue GPIO25, all active low; a NeoPixel on GPIO12 |
| UART 0, UART 1 | UART0 and UART1, on the pins that the firmware selects |
| USB | [Serial port of the firmware](connecting.md#usb-serial-port) |

## Seeed Studio XIAO RP2350

<img src="../assets/boards/xiao-rp2350.png" alt="Pinout of the XIAO RP2350" width="420">

| | |
|---|---|
| LEDs | yellow GPIO25, active low; a NeoPixel on GPIO22 |
| UART 0, UART 1 | UART0 and UART1, on the pins that the firmware selects |
| USB | [Serial port of the firmware](connecting.md#usb-serial-port) |

## Seeed Studio XIAO CH32X035

<img src="../assets/boards/xiao-ch32x035.png" alt="Pinout of the XIAO CH32X035" width="420">

| | |
|---|---|
| LED | PA4, active low; the data line of the WS2812 is PB8 (its colour is not decoded) |
| Buttons | R pulls PB12 low; B pulls the USB D+ line high (PC17) |
| UART 0 | USART1 on D6 (TX, PB10) and D7 (RX, PB11) |
| Battery voltage | ADC channel 10 reads half of it while PB9 is high |

`--input` and scenarios take pad names, D0–D17, or a number: PA0 is 0, PB0 is 16 and
PC0 is 32. The pads behind D0–D17 are:

| D0–D3 | D4, D5 | D6, D7 | D8–D10 | D11 | D12–D14 | D15 | D16, D17 |
|---|---|---|---|---|---|---|---|
| PA0–PA3 | PC19, PC18 | PB10, PB11 | PA5–PA7 | PC3 | PB0, PB3, PB4 | PB1 and PB5 | PB6, PB7 |

## Seeed Studio XIAO nRF52840

<img src="../assets/boards/xiao-nrf52840.png" alt="Pinout of the XIAO nRF52840" width="420">

| | |
|---|---|
| LEDs | red P0.26, green P0.30, blue P0.06, all active low |
| Terminal 0 | UART0 or UARTE0, TX D6, RX D7 |
| Terminal 1 | UARTE1 |
| [SPI and I2C targets](connecting.md#nrf52840-serial-wiring) | SPIS0–2 and TWIS0–1 |

D0–D10 are P0.02, P0.03, P0.28, P0.29, P0.04, P0.05, P1.11, P1.12, P1.13, P1.14 and
P1.15. `--input` numbers P0.00–P0.31 as 0–31 and P1.00–P1.15 as 32–47; VCD signals are
also named `P1_15`.

## Blue Pill

<img src="../assets/boards/blue-pill.png" alt="Pinout of the Blue Pill" width="420">

| | |
|---|---|
| LED | PC13, active low |
| UART 0 | USART1 on PA9 and PA10 |
| UART 1, UART 2 | USART2 on PA2 and PA3, USART3 on PB10 and PB11 |
| USB | [Serial port of the firmware](connecting.md#usb-serial-port). The pull-up is fixed (R10): firmware disconnects by driving PA12 low |

## Nucleo-64

Nucleo-F411RE. The F446RE and L476RG have the same pinout:

<img src="../assets/boards/nucleo-f411re.png" alt="Pinout of the Nucleo-F411RE" width="560">

Nucleo-G071RB:

<img src="../assets/boards/nucleo-g071rb.png" alt="Pinout of the Nucleo-G071RB" width="560">

| | |
|---|---|
| LED | PA5 (LD2, on the G071RB LD4) |
| Button | B1 on PC13 |
| UART 0 | USART2 on PA2 and PA3, connected to the ST-LINK virtual COM port |
| USB | No MCU connector. Rust tests can [wire PA11 and PA12](connecting.md#usb-serial-port) on F411RE, F446RE and L476RG |

## Nucleo-144

Nucleo-H743ZI2. The H753ZI has the same pinout:

<img src="../assets/boards/nucleo-h743zi2.png" alt="Pinout of the Nucleo-H743ZI2" width="420">

| | |
|---|---|
| LEDs | LD1 on PB0, LD2 on PE1, LD3 on PB14 |
| Button | B1 on PC13 |
| UART 0 | USART3 on PD8 and PD9, connected to the ST-LINK virtual COM port |
| USB | [Serial port of the firmware](connecting.md#usb-serial-port) on the user connector CN13 |
| Ethernet | [Connected with `--ethernet`](connecting.md#ethernet) |

DAC channels 1 and 2 can drive PA4 and PA5 (ADC1/2 inputs 18 and 19),
ADC2 inputs 16 and 17 internally, or both. Select the route in `DAC_MCR`.
In Rust tests, `report_ram_error` on either board reports a single or double
error to RAMECC without changing RAM.

The [board notes](../board/nucleo-h743zi2/README.md#analog-inputs) list the channel
numbers of the analog inputs.

## Nordic nRF52840 DK

<img src="../assets/boards/nrf52840-dk.png" alt="Pinout of the nRF52840 DK" width="420">

| | |
|---|---|
| LEDs | LED1–LED4 on P0.13–P0.16, active low |
| Buttons | B1–B4 on P0.11, P0.12, P0.24 and P0.25, active low |
| Terminal 0 | UART0 or UARTE0, TX P0.06, RX P0.08 |
| Terminal 1 | UARTE1 |
| [SPI and I2C targets](connecting.md#nrf52840-serial-wiring) | SPIS0–2 and TWIS0–1 |

Pins are numbered as on the XIAO nRF52840.

## Run firmware on your own board

Build a CLI with your wiring when a stock board has the right MCU but different pins.
[The custom board example](../examples/custom-board/src/main.rs) uses an STM32F411
with its LED on PA1. From the repository root, run

```sh
cd examples/custom-board
cargo test --locked
cargo run --locked -- run firmware.elf --board panel --steps 1000
```

Implement `mimop::stm32f4::Wiring` and pass `Board::<Panel>::new` to
`Cli::new().board(Panel::ID, Board::<Panel>::new)`. Use a unique ID for saved
states. GPIO numbers start at 0 for PA0, 16 for PB0 and 32 for PC0. Use
`Wiring::connect` for connections that need a live board. It runs on a fresh
board and after firmware replaces the peripherals.

Call `cli.emulator("panel")` to use the same constructor in Rust. After loading
firmware, [attach SPI and I2C targets](connecting.md#components-written-in-rust).
The example tests that execution after restoring a checkpoint produces the same
state as uninterrupted execution. The installed mimop binary keeps its own board list.

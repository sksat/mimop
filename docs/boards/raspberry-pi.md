# Raspberry Pi Pico and Pico 2

The Pico 2 has the pinout of the Pico and a newer MCU.

| Board | `--board` | MCU |
|---|---|---|
| [Raspberry Pi Pico](pico.md) | `pico` | [RP2040](../mcu/rp2040.md) |
| [Raspberry Pi Pico 2](pico2.md) | `pico2` | [RP2350](../mcu/rp2350.md) |

## Pinouts

| [Raspberry Pi Pico](pico.md) | [Raspberry Pi Pico 2](pico2.md) |
|:-:|:-:|
| [<img src="../../assets/boards/pico.png" alt="Pinout of the Raspberry Pi Pico" width="320">](pico.md) | [<img src="../../assets/boards/pico2.png" alt="Pinout of the Raspberry Pi Pico 2" width="320">](pico2.md) |

## Parts of the boards

<!-- support:begin boards:pico,pico2 -->
| Part | [Raspberry Pi Pico](pico.md) | [Raspberry Pi Pico 2](pico2.md) |
|---|:-:|:-:|
| LED | ✅ | ✅ |
| UART 0 | ✅ | ✅ |
| UART 1 | ✅ | ✅ |
| USB | 🟡 | 🟡 |
| Flash chip | ✅ | ✅ |
| BOOTSEL button | ✅ | ✅ |
| RUN pin | ✅ | ✅ |
| VSYS measurement | ✅ | ✅ |
| Regulator | ✅ | ✅ |
<!-- support:end -->

✅ emulated, 🟡 partly emulated, ❌ not emulated yet, · not on this board

## RUN, 3V3_EN and VSYS

These pins are not GPIOs. In the browser, click RUN or 3V3_EN to hold it
low, and click it again to release it. Click VSYS to set the voltage at GPIO29, a third of VSYS.
In a file for [`--input`](../testing.md#timed-input) and in scenarios, the pins are the buttons `run` and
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

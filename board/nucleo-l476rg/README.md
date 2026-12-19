# essiun-nucleo-l476rg

Nucleo-L476RG board profile for the essiun STM32L476RG emulator.
UM1724 (MB1136) connects LD2 to PA5 (active high), B1 to PC13
(active low with a pull-up), and the ST-LINK virtual COM port to
USART2 on PA2/PA3 (AF7). X2 supplies a 32.768 kHz LSE on PC14/PC15.
UM1724 §6.7.1: MB1136 C-02 and later route the 8 MHz ST-LINK MCO to OSC_IN.

Use `essiun run firmware.elf --board nucleo-l476rg`. UART 0 is the VCP.
GPIO numbers span PA0 = 0 through PD15 = 63. Only A, B, C and PD2
are bonded in this window. PH0/PH1 lie outside the 64-bit snapshot.
RTT scans the contiguous 128 KiB SRAM window at 0x20000000.

### Analog inputs

Host ADC channels 1–16 take voltages from 0 to 3.3 V. Unset inputs read
zero. The model drives the analog node directly and ignores GPIO ASCR.
ADC1 and ADC2 share all sixteen inputs. ADC3 shares channels 1–4.

| Arduino header (UM1724) | Pad | ADC channel |
|---|---|---|
| A0 | PA0 | 5 |
| A1 | PA1 | 6 |
| A2 | PA4 | 9 |
| A3 | PB0 | 15 |
| A4 | PC1 | 2 |
| A5 | PC0 | 1 |

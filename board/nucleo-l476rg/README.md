# essiun-nucleo-l476rg

Nucleo-L476RG board profile for the essiun STM32L476RG emulator.
UM1724 (MB1136) connects LD2 to PA5 (active high), B1 to PC13
(active low with a pull-up), and the ST-LINK virtual COM port to
USART2 on PA2/PA3 (AF7). X2 supplies a 32.768 kHz LSE on PC14/PC15.
HSE is absent because ST-LINK MCO routing depends on solder bridges.

Use `essiun run firmware.elf --board nucleo-l476rg`. UART 0 is the VCP.
GPIO numbers span PA0 = 0 through PD15 = 63. Only A, B, C and PD2
are bonded in this window. PH0/PH1 lie outside the 64-bit snapshot.
RTT scans the contiguous 128 KiB SRAM window at 0x20000000.

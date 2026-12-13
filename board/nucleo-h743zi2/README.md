# Nucleo-H743ZI2

MB1364 with STM32H743ZITx rev V. UM2407 §§6–7 defaults to the ST-LINK V3
8 MHz MCO on PH0 in bypass mode (SB45 ON, SB3/SB4 OFF). The 32.768 kHz LSE
crystal is fitted. With PWR_CR1.DBP set, enabling LSE in RCC_BDCR makes
LSERDY visible immediately. RTC registers remain unmodelled.

UART 0 is USART3 on PD8/PD9 AF7. B1 drives PC13 high against the pull-down.
The 64-bit board GPIO interface covers PA–PD. The generic LED indicator shows
LD1. The board's leds() method returns LD1 green PB0, LD2 yellow PE1 and
LD3 red PB14 in order, all active high. RTT scans 128 KiB of DTCM first,
then 512 KiB of AXI SRAM.

Run an ELF with `essiun run firmware.elf --board nucleo-h743zi2` (CLI only).
Link the vector table at `0x08000000`. Address zero is ITCM RAM. The board
starts on the 64 MHz HSI and supports PLL1 up to 480 MHz at VOS0.

B1 supports polling and EXTI13 via EXTI15_10. GPIO edges can also wake WFE.
PLL1–3 support fractional N. TIM1–8 and TIM12–17 support update interrupts.
Timers with channels support capture, compare and PWM on GPIO alternate
functions. LPTIM, HRTIM and DMA remain unmodelled. MPU accesses
halt execution. FPv5-D16 runs bit-exact double-precision arithmetic.
Cache maintenance validates set/way operands and adds no timing cost.
The stm32h7xx-hal `serial` test uses USART3 on PC10/PC11, so its output is
visible at the peripheral but does not reach the virtual COM port.

# Nucleo-H743ZI2

MB1364 with STM32H743ZITx rev V. UM2407 §§6–7 defaults to the ST-LINK V3
8 MHz MCO on PH0 in bypass mode (SB45 ON, SB3/SB4 OFF). The 32.768 kHz LSE
crystal is fitted. With PWR_CR1.DBP set, enabling LSE in RCC_BDCR makes
LSERDY visible immediately. RTC registers remain unmodelled.

UART 0 is USART3 on PD8/PD9 AF7. B1 drives PC13 high against the pull-down.
The 64-bit board GPIO interface covers PA–PD. The generic LED indicator shows
LD1. The board's leds() method returns LD1 green PB0, LD2 yellow PE1 and
LD3 red PB14 in order, all active high. RTT scans the 128 KiB DTCM window.

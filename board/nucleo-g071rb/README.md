# Nucleo-G071RB

STM32G071RB board profile. LD4 is PA5 (active high), B1 is PC13 (active low with external pull-up), and ST-LINK VCP is USART2 on PA2/PA3 AF1. The UM2324 connector figure labels PA2/PA3 as USART1, but its pin and ST-LINK tables identify USART2. This profile follows those tables. ST-LINK MCO depends on solder bridges, so HSE is absent.

The fixed package positions and board signal assignments are checked against STM32_open_pin_data tag `STM32CubeMX-DB.6.0.190`; its Nucleo `.ioc` also identifies the VCP as USART2.

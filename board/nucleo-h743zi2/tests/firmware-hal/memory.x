/* STM32H743ZI: 2 MiB flash; DTCM for .data/.bss/stack like the stm32h7xx-hal examples. */
MEMORY {
    FLASH : ORIGIN = 0x08000000, LENGTH = 2M
    RAM : ORIGIN = 0x20000000, LENGTH = 128K
}

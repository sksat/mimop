/* STM32H743ZI: 2 MiB flash; DTCM for .data/.bss/stack like the stm32h7xx-hal examples. */
MEMORY {
    FLASH : ORIGIN = 0x08000000, LENGTH = 2M
    RAM : ORIGIN = 0x20000000, LENGTH = 128K
    AXI : ORIGIN = 0x24000000, LENGTH = 512K
    SRAM4 : ORIGIN = 0x38000000, LENGTH = 64K
}

/* DMA1 cannot access the default DTCM section (RM0433 §2.1). */
SECTIONS {
    .sram4.buffers (NOLOAD) : { *(.sram4.buffers) } > SRAM4
    .axisram.buffers (NOLOAD) : { *(.axisram.buffers .axisram) } > AXI
} INSERT AFTER .uninit;

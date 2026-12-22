MEMORY {
    FLASH : ORIGIN = 0x08000000, LENGTH = 2M
    RAM : ORIGIN = 0x20000000, LENGTH = 128K
    SRAM3 : ORIGIN = 0x30040000, LENGTH = 32K
}

/* The Ethernet DMA cannot access the default DTCM section (RM0433 §2.1). */
SECTIONS {
    .sram3 (NOLOAD) : ALIGN(4) { *(.sram3 .sram3.*) } > SRAM3
} INSERT AFTER .uninit;

ENTRY(reset)
MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1024K
         SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }
SECTIONS {
  .vectors ORIGIN(FLASH) : { KEEP(*(.vectors)) } > FLASH
  .text : { *(.text*) *(.rodata*) } > FLASH
  .data : { *(.data*) } > SRAM AT> FLASH
  .bss (NOLOAD) : { *(.bss*) } > SRAM
}

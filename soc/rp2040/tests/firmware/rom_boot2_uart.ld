MEMORY { FLASH (rx) : ORIGIN = 0x10000100, LENGTH = 0x1fff00 }
SECTIONS {
  .text : { KEEP(*(.vectors)) *(.text*) *(.rodata*) } > FLASH
  /DISCARD/ : { *(.ARM.*) *(.comment) }
}

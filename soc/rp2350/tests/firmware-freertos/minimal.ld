/* RP2350 FreeRTOS fixture; kernel and port sources use the pinned submodule. */
MEMORY { SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 512K }
SECTIONS {
  .text : { __vectors_start = .; KEEP(*(.vectors)) *(.text*) *(.rodata*) *(.data*) } > SRAM
  .bss (NOLOAD) : { __bss_start = .; *(.bss*) *(COMMON) . = ALIGN(4); __bss_end = .; } > SRAM
  ASSERT(. <= 0x20070000, "firmware overlaps marker block")
  .markers 0x20070000 (NOLOAD) : { KEEP(*(.markers)) } > SRAM
  __stack_top = ORIGIN(SRAM) + LENGTH(SRAM);
  /DISCARD/ : { *(.ARM.*) *(.comment) }
}

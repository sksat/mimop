MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1024K
         SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }
PHDRS { flash PT_LOAD FLAGS(5); data PT_LOAD FLAGS(6);
        bss PT_LOAD FLAGS(6); markers PT_LOAD FLAGS(6); }
SECTIONS {
  .text : { __vectors_start = .; KEEP(*(.vectors)) *(.text*) *(.rodata*) } > FLASH :flash
  .data : { . = ALIGN(4); __data_start = .; *(.data*) . = ALIGN(4); __data_end = .; } > SRAM AT > FLASH :data
  __data_load = LOADADDR(.data);
  .bss (NOLOAD) : AT(ADDR(.bss)) { . = ALIGN(4); __bss_start = .; *(.bss*) *(COMMON) . = ALIGN(4); __bss_end = .; } > SRAM :bss
  ASSERT(. <= 0x2001f000, "firmware overlaps markers")
  .markers 0x2001f000 (NOLOAD) : { KEEP(*(.markers)) } > SRAM :markers
  __stack_top = ORIGIN(SRAM) + LENGTH(SRAM);
  /DISCARD/ : { *(.ARM.exidx*) *(.comment) }
}

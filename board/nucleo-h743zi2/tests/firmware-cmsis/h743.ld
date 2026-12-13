MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 2048K
         SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 128K }
PHDRS { flash PT_LOAD FLAGS(5); data PT_LOAD FLAGS(6); bss PT_LOAD FLAGS(6); }
SECTIONS {
  .text : { __vectors_start = .; KEEP(*(.isr_vector)) *(.text*) *(.rodata*) } > FLASH :flash
  .data : { . = ALIGN(4); _sdata = .; *(.data*) . = ALIGN(4); _edata = .; } > SRAM AT > FLASH :data
  _sidata = LOADADDR(.data);
  .bss (NOLOAD) : AT(ADDR(.bss)) { . = ALIGN(4); _sbss = .; *(.bss*) *(COMMON) . = ALIGN(4); _ebss = .; } > SRAM :bss
  _estack = ORIGIN(SRAM) + LENGTH(SRAM);
  /DISCARD/ : { *(.ARM.exidx*) *(.comment) }
}

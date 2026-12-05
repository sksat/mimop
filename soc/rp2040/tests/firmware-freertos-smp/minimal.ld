MEMORY { SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 256K }
SECTIONS {
  .text : { KEEP(*(.vectors)) *(.text*) *(.rodata*) __init_array_start = .; KEEP(*(.init_array*)) __init_array_end = .; } > SRAM
  .data : { __data_start = .; *(.data*) __data_end = .; } > SRAM
  __data_load = LOADADDR(.data);
  .bss (NOLOAD) : { __bss_start = .; *(.bss*) *(COMMON) __bss_end = .; } > SRAM
  /DISCARD/ : { *(.ARM.*) *(.comment) }
}

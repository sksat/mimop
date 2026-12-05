RAM_ORIGIN = 0x80000000;
RAM_LENGTH = 0x08000000;
NUM_HARTS = 1;
STACK_SIZE = 0x80;
OUTPUT_ARCH(riscv)
ENTRY(rvtest_entry_point)
MEMORY { ram (rwx) : ORIGIN = RAM_ORIGIN, LENGTH = RAM_LENGTH }
PROVIDE(__num_harts = NUM_HARTS);
/* Committed QEMU signatures contain absolute addresses. Keep layout independent
   of lld's version-specific handling of dot assignments and empty sections. */
SECTIONS {
  .text.init RAM_ORIGIN : { *(.text.init) } > ram
  .text.rvtest : { *(.text.rvtest) *(.text.rvtest.*) } > ram
  .data ALIGN(0x4000) : { *(.rodata) *(.rodata.*) *(.srodata) *(.srodata.*) *(.data) *(.data.*) *(.sdata) *(.sdata.*) } > ram
  .bss ALIGN(16) (NOLOAD) : { *(.sbss) *(.sbss.*) *(.bss) *(.bss.*) *(COMMON) } > ram
  .stack ALIGN(16) (NOLOAD) : { __stack_bottom = .; . += STACK_SIZE; __stack_top = .; } > ram
  .text.rvmodel ALIGN(0x1000) : { *(.text.rvmodel) *(.text.rvmodel.*) *(.text) *(.text.*) } > ram
  _end = ALIGN(0x1000);
  ASSERT(_end <= ORIGIN(ram) + LENGTH(ram), "ACT ELF exceeds RAM")
}

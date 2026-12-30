ENTRY(reset)
SECTIONS {
  . = 0x10070100;
  .vectors : { LONG(0x20042000) LONG(reset) }
  .text : { *(.text*) *(.rodata*) }
  /DISCARD/ : { *(.ARM.exidx*) *(.defmt*) }
}

/* Flash images whose layout the boot ROM reads. */
MEMORY
{
    FLASH (rx) : ORIGIN = 0x10000000, LENGTH = 4M
}

SECTIONS
{
    .text : { *(.text*) } > FLASH
    /DISCARD/ : { *(.ARM.*) *(.comment) }
}

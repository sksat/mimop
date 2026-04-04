/* Minimal linker script for RP2350 M33 E2E firmware tests.
 * Places everything in a single SRAM region at 0x20000000 (520 KB).
 */
MEMORY
{
    SRAM (rwx) : ORIGIN = 0x20000000, LENGTH = 520K
}

SECTIONS
{
    .text : {
        *(.vectors)
        *(.text*)
        *(.rodata*)
        *(.data*)
    } > SRAM

    /DISCARD/ : { *(.ARM.*) *(.comment) *(.debug*) }
}

@ Minimal RP2040 firmware: vector table + store R0=#42 to SRAM + infinite loop
@ No SDK, no boot2, skip-boot mode (loaded directly to SRAM)

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000        @ Initial SP (top of SRAM)
    .word reset_handler + 1 @ Reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    movs r0, #42
    ldr  r1, =0x20010000   @ target SRAM address
    str  r0, [r1, #0]
    b    .                  @ infinite loop

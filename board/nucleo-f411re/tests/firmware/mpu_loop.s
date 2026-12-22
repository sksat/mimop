.syntax unified
.cpu cortex-m4
.thumb

.section .vectors, "a", %progbits
.word 0x20010000, reset     @ Keep the stack inside the common 64 KiB SRAM region.

.section .text.reset, "ax", %progbits
.global reset
.thumb_func
reset:
    ldr r0, =0xe000ed90
    ldr r1, =0x08000010
    str r1, [r0, #12]
    ldr r1, =0x06000025    @ 512 KiB flash, RO executable
    str r1, [r0, #16]
    ldr r1, =0x20000011
    str r1, [r0, #12]
    ldr r1, =0x1300001f    @ 64 KiB SRAM, RW XN
    str r1, [r0, #16]
    movs r1, #5
    str r1, [r0, #4]
    dsb
    isb

    ldr r2, =0x20000000
    movs r1, #1
again:
    movs r0, #64
loop:
    adds r1, r1, #3
    eor.w r1, r1, r1, lsl #1
    str r1, [r2]
    ldr r1, [r2]
    push {r0-r3}
    pop {r0-r3}
    subs r0, r0, #1
    bne loop
    b again

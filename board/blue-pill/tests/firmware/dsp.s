.syntax unified
.cpu cortex-m4
.thumb
.section .vectors, "a", %progbits
.word 0x20005000, reset
.org 6 * 4
.word usage_fault
.text
.global reset
.thumb_func
reset:
    ldr r0, =0xe000ed24
    mov r1, #(1 << 18)
    str r1, [r0]
    qadd r2, r1, r1
    b .
.thumb_func
usage_fault:
    ldr r0, =0xe000ed28
    ldr r1, [r0]
    mov r0, #0x20000000
    str r1, [r0]
    b .

@ Sum of an array using pre-indexed LDR — exercises Thumb-2 32-bit
@ load/store with P=1, U=1, W=1 (writeback). GCC emits this pattern
@ for simple loops at -O2. Hand-written here to test the exact form
@ without depending on C compilation.
@
@ Computes sum({10, 20, 30, 40, 50}) = 150.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20040000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ Load array base into r0
    movw    r0, #:lower16:arr
    movt    r0, #:upper16:arr

    @ sum = 0
    movs    r2, #0

    @ Set r3 one word before arr; the pre-index load pattern
    @ advances r3 first, then reads.
    subs    r3, r0, #4
    @ End address (one past last element): arr + 5*4 = arr + 20
    adds    r0, r0, #20

loop:
    ldr.w   r1, [r3, #4]!           @ r3 += 4; r1 = *r3 (pre-indexed)
    cmp     r3, r0
    add     r2, r2, r1
    bne     loop

    @ Store result (should be 150)
    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r2, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt

.align 2
arr:
    .word 10
    .word 20
    .word 30
    .word 40
    .word 50

.pool

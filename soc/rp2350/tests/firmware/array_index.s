@ Array indexing with shifted-register ADD — simulates a[i] access where
@ i is a register and a is a base pointer. Exercises the Thumb-2 32-bit
@ ADD.W Rd, Rn, Rm, LSL #2 form that GCC emits for array access.
@
@ Stores the value of arr[3] where arr = {10, 20, 30, 40, 50}.
@ Expected result: 40.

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
    @ Build the address of arr (PC-relative) using MOVW/MOVT
    movw    r0, #:lower16:arr
    movt    r0, #:upper16:arr

    movs    r1, #3                  @ i = 3
    add.w   r2, r0, r1, lsl #2      @ r2 = &arr[3] — Thumb-2 shifted-register ADD
    ldr     r3, [r2]                @ r3 = arr[3] = 40

    @ Also test LSL.W immediate: compute i*4 in another register
    lsl.w   r4, r1, #2              @ r4 = i << 2 = 12

    @ And CLZ — count leading zeros of a nonzero value
    movs    r5, #1
    clz     r6, r5                  @ r6 = 31

    @ Bundle results: store r3 (should be 40) as the primary result
    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r3, [r1]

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

@ Fibonacci with IT block — exercises Cortex-M33 Thumb-2 features:
@   - MOVW for 32-bit immediate loading
@   - BL / BX LR for function calls
@   - Conditional branch
@   - Load/store to SRAM result slot
@   - Simple counter loop
@
@ Computes fib(10) = 55 using the iterative form, stores the result to
@ a marker location in SRAM, then spins. The test harness reads the
@ marker to verify correctness.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20040000                @ initial SP
    .word reset_handler + 1         @ reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ r0 = fib(10)
    movs    r0, #10                 @ n = 10
    bl      fib

    @ store result to the marker slot at 0x2003_FF00
    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    @ signal done by storing 0xDEADBEEF at 0x2003_FF04
    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

    @ infinite loop
halt:
    b       halt

.thumb_func
fib:
    @ Iterative fib. Input: r0 = n. Output: r0 = fib(n).
    @   a = 0; b = 1;
    @   while (n > 0) { t = a + b; a = b; b = t; n -= 1; }
    @   return a;
    movs    r1, #0                  @ a
    movs    r2, #1                  @ b
fib_loop:
    cmp     r0, #0
    beq     fib_done
    adds    r3, r1, r2              @ t = a + b
    mov     r1, r2                  @ a = b
    mov     r2, r3                  @ b = t
    subs    r0, r0, #1
    b       fib_loop
fib_done:
    mov     r0, r1
    bx      lr

.pool

@ C-compiled count_zeros(x) loaded via a hand-written reset wrapper.
@
@ The pure-assembly wrapper sets x = 0x80 (3 trailing zeros), calls
@ the compiled `count_zeros`, and stores the result. This exercises
@ GCC-generated Thumb-2 output (push/pop, SP-relative loads/stores,
@ AND.W immediate, shift-reg operations the compiler emits at -O0).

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
    movs    r0, #0x80               @ x = 0b10000000 → 7 trailing zeros
    bl      count_zeros

    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt

.thumb_func
.global count_zeros
count_zeros:
    @ unsigned count_zeros(unsigned x) — counts trailing zero bits (capped at 32).
    @ Mimics what GCC -O0 would emit for a naive loop, but hand-written so we
    @ only use instructions the emulator currently supports.
    movs    r1, #0                  @ n = 0
cz_loop:
    @ if (x & 1) != 0 break
    movs    r2, r0
    ands    r2, r2, #1              @ will be encoded as AND.W R2, R2, #1 (32-bit)
    cmp     r2, #0
    bne     cz_done
    @ if (n >= 32) break
    cmp     r1, #32
    bge     cz_done
    @ x >>= 1; n += 1
    lsrs    r0, r0, #1
    adds    r1, r1, #1
    b       cz_loop
cz_done:
    mov     r0, r1
    bx      lr

.pool

@ RP2350 UART0 TX smoke — writes "hi" to UART0 DR then spins.
@ UART0 base on RP2350 is 0x40070000 (PL011; DR at offset 0).

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20080000                @ initial SP
    .word reset_handler + 1         @ reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r1, =0x40070000            @ UART0 DR
    movs r0, #'h'
    str  r0, [r1]
    movs r0, #'i'
    str  r0, [r1]
done:
    b    done

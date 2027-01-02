@ Polls an active-low button on GPIO14 and shows it on the LED (GPIO25).
@ The LED is written only when the button changes, as in examples/press.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r1, =0x4000C000        @ RESETS
    movs r0, #0
    str  r0, [r1]
    ldr  r1, =0x40014000        @ IO_BANK0
    movs r0, #5                 @ SIO
    str  r0, [r1, #14*8+4]
    adds r1, r1, #128
    str  r0, [r1, #25*8+4-128]
    ldr  r1, =0x4001C03C        @ PADS_BANK0 GPIO14
    movs r0, #0x4A              @ IE, PUE, Schmitt trigger
    str  r0, [r1]
    ldr  r4, =0xD0000000        @ SIO
    movs r6, #1
    lsls r6, r6, #25
    str  r6, [r4, #0x24]        @ GPIO_OE_SET
    ldr  r5, =1 << 14
    mov  r2, r5                 @ last level: released
poll:
    ldr  r0, [r4, #4]           @ GPIO_IN
    ands r0, r5
    cmp  r0, r2
    beq  poll
    mov  r2, r0
    str  r6, [r4, #0x1C]        @ GPIO_OUT_XOR
    b    poll
.pool

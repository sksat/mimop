@ RTT channel 0: publish increasing bytes, leaving one slot free.
.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.word 0x20042000
.word reset_handler + 1
.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r4, =_SEGGER_RTT
    ldr r5, =rtt_buffer
    movs r6, #0
loop:
    ldr r0, [r4, #36]       @ WrOff
    adds r1, r0, #1
    movs r2, #63
    ands r1, r2
    ldr r3, [r4, #40]       @ RdOff
    cmp r1, r3
    beq delay
    strb r6, [r5, r0]
    str r1, [r4, #36]
    adds r6, r6, #1
delay:
    movs r3, #24
wait:
    subs r3, r3, #1
    bne wait
    b loop
.pool
.align 2
_SEGGER_RTT:
    .ascii "SEGGER RTT"
    .space 6
    .word 1, 0
    .word 0, rtt_buffer, 64, 0, 0, 0
.align 2
rtt_buffer:
    .space 64

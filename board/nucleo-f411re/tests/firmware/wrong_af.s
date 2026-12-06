.syntax unified
.cpu cortex-m4
.thumb
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =0x40023830
    ldr r1, [r0]
    orr r1, r1, #1
    str r1, [r0]
    ldr r0, =0x40023840
    ldr r1, [r0]
    orr r1, r1, #(1 << 17)
    str r1, [r0]
    ldr r0, =0x40020000
    ldr r1, [r0]
    bic r1, r1, #(3 << 10)
    orr r1, r1, #(1 << 10)
    bic r1, r1, #(3 << 4)
    bic r1, r1, #(3 << 6)
    orr r1, r1, #(1 << 4)
    orr r1, r1, #(2 << 6)
    str r1, [r0]
    ldr r0, =0x40020020
    ldr r1, [r0]
    bic r1, r1, #(0xff << 8)
    orr r1, r1, #(0x77 << 8)
    str r1, [r0]
    ldr r4, =0x40004400
    movs r1, #0x8b
    str r1, [r4, #8]
    ldr r1, =0x200c
    str r1, [r4, #12]
    ldr r5, =message
send:
    ldrb r6, [r5], #1
    cbz r6, blink
poll_txe:
    ldr r1, [r4]
    tst r1, #0x80
    beq poll_txe
    str r6, [r4, #4]
    b send
blink:
    ldr r7, =0x40020018
    movs r6, #3
edge:
    movs r1, #32
    str r1, [r7]
    movs r2, #80
delay_on:
    subs r2, r2, #1
    bne delay_on
    ldr r1, =0x00200000
    str r1, [r7]
    movs r2, #80
delay_off:
    subs r2, r2, #1
    bne delay_off
    subs r6, r6, #1
    bne edge
poll_tc:
    ldr r1, [r4]
    tst r1, #0x40
    beq poll_tc
park:
    b park
.section .rodata
message: .asciz "Hello, Nucleo!\r\n"

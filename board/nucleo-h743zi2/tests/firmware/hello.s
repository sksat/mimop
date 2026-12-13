.include "common.inc"
    vcp 556
    ldr r0, =banner
    bl puts
    ldr r4, =GPIOB
    ldr r0, [r4]
    bic r0, #2
    str r0, [r4]
    movs r5, #6
blink:
    and r0, r5, #1
    eor r0, #1
    str r0, [r4, #0x14]
    movs r1, #100
1:  subs r1, #1
    bne 1b
    subs r5, #1
    bne blink
    ldr r4, =GPIOC
    ldr r0, [r4]
    bic r0, #(3<<26)
    str r0, [r4]
    ldr r0, [r4, #0x10]
    ubfx r0, r0, #13, #1
    adds r0, #'0'
    bl putc
    ldr r0, =newline
    bl puts
    idle
.section .rodata
banner: .asciz "hello\r\n"
newline: .asciz "\r\n"

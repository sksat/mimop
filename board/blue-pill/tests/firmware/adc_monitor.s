.include "common.inc"
.equ ADC1, 0x40012400

.text
.global reset
.thumb_func
reset:
    setup 69, 0x2008, (1 << 9)
    ldr r0, =GPIOA
    ldr r1, =0x44444440 @ PA0 analog, other CRL pins at reset defaults
    str r1, [r0]

    ldr r6, =ADC1
    movs r1, #1
    str r1, [r6, #8]
    movs r1, #9
    str r1, [r6, #8]
wait_rstcal:
    ldr r1, [r6, #8]
    tst r1, #8
    bne wait_rstcal
    movs r1, #5
    str r1, [r6, #8]
wait_cal:
    ldr r1, [r6, #8]
    tst r1, #4
    bne wait_cal

    systick 1999999, 5 @ 250 ms at HSI 8 MHz
sample:
    @ RM0008 §11.12.3: rewriting ADON starts one conversion. SQR1 and SQR3 default to IN0 alone.
    movs r1, #1
    str r1, [r6, #8]
wait_eoc:
    ldr r1, [r6]
    tst r1, #2
    beq wait_eoc
    ldr r7, [r6, #76]

    ldr r0, =GPIOC
    mov r1, #PC13
    cmp r7, #0x800
    blo update_led
    lsl r1, r1, #16 @ BSRR reset sinks the active-low LED
update_led:
    str r1, [r0, #16]

    ldr r4, =USART1
    print_line
    ldr r5, =hex
    movs r3, #8
digit:
    lsr r0, r7, r3
    and r0, r0, #15
    ldrb r0, [r5, r0]
    bl putc
    subs r3, #4
    bpl digit
    movs r0, #13
    bl putc
    movs r0, #10
    bl putc

    ldr r4, =SYST_CSR
wait_wrap:
    ldr r1, [r4]
    tst r1, #(1 << 16)
    beq wait_wrap
    b sample

.thumb_func
putc:
    ldr r1, [r4]
    tst r1, #(1 << 7)
    beq putc
    str r0, [r4, #4]
    bx lr

.section .rodata
message: .asciz "A0=0x"
hex: .ascii "0123456789abcdef"

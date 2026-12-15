.include "common.inc"
    ldr r4, =PWR
    ldr r0, [r4, #12]
    bic r0, #5
    orr r0, #2
    str r0, [r4, #12]
1:  ldr r0, [r4, #4]
    tst r0, #0x2000
    beq 1b
    ldr r5, =RCC
.ifndef KEEP_VOS3
    mov r0, #0xc000
    str r0, [r4, #24]
    bl vos_ready
.endif
.if MHz == 480
    movs r0, #2
    str r0, [r5, #0xf4]
    ldr r1, =0x5800042c
    movs r0, #1
    str r0, [r1]
    bl vos_ready
.endif
    ldr r0, =0x50001
    str r0, [r5]
1:  ldr r0, [r5]
    tst r0, #(1<<17)
    beq 1b
    @ RM0433 §8.7. HSE/4 = 2 MHz, wide VCO, RGE 2–4 MHz, P/Q/R enabled.
    movs r0, #0x42
    str r0, [r5, #0x28]
    ldr r0, =0x70004
    str r0, [r5, #0x2c]
    ldr r0, =((MHz-1) | (1<<9) | (3<<16) | (1<<24))
    str r0, [r5, #0x30]
    ldr r0, =0x1050001
    str r0, [r5]
1:  ldr r0, [r5]
    tst r0, #(1<<25)
    beq 1b
    ldr r1, =0x52002000
    movs r0, #ACR
    str r0, [r1]
1:  ldr r2, [r1]
    cmp r2, r0
    bne 1b
    movs r0, #0x48
    str r0, [r5, #24]
    mov r0, #0x440
    str r0, [r5, #28]
    movs r0, #0x40
    str r0, [r5, #32]
    movs r0, #3
    str r0, [r5, #16]
1:  ldr r0, [r5, #16]
    and r0, #0x38
    cmp r0, #24
    bne 1b
.ifdef TIMER_ONLY
.include "tim.inc"
.else
.ifndef SYSTICK_ONLY
    ldr r0, =RCC
    movs r1, #14
    str r1, [r0, #0xe0]
    ldr r0, =GPIOB
    movs r1, #1
    str r1, [r0]
    ldr r0, =GPIOC
    movs r1, #0
    str r1, [r0]
    vcp ((MHz*250000+57600)/115200)
.endif
    ldr r4, =0x20000000
    movs r0, #0
    str r0, [r4]
    ldr r1, =0xe000e010
    ldr r2, =(MHz*1000-1)
    str r2, [r1, #4]
    str r0, [r1, #8]
    movs r0, #7
    str r0, [r1]
.ifndef SYSTICK_ONLY
    ldr r0, =banner
    bl puts
.endif
    idle
.endif

.thumb_func
vos_ready:
    ldr r0, [r4, #24]
    tst r0, #0x2000
    beq vos_ready
    bx lr
.thumb_func
systick:
    ldr r0, =0x20000000
    ldr r1, [r0]
    adds r1, #1
.ifdef BLINK_MS
    @ A visible half-period exceeds the 24-bit SysTick reload at 400 MHz.
    cmp r1, #BLINK_MS
    bhs blink_due
    str r1, [r0]
    bx lr
blink_due:
    movs r1, #0
.endif
    str r1, [r0]
.ifndef SYSTICK_ONLY
    ldr r0, =GPIOB
    ldr r1, [r0, #20]
    eor r1, #1
    str r1, [r0, #20]
    ldr r0, =GPIOC
    ldr r0, [r0, #16]
    ubfx r0, r0, #13, #1
    adds r0, #'0'
    b putc
.else
    bx lr
.endif
.section .rodata
banner:
.if MHz == 480
    .asciz "clock480\r\n"
.else
    .asciz "clock400\r\n"
.endif

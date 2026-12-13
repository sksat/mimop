.include "common.inc"
    cpsid i
    vcp 556, 45
    ldr r1, =0xe000e104
    movs r0, #128
    str r0, [r1]
    @ PM0253. Only the upper nibble survives. A tie would favor SysTick.
    ldr r1, =0xe000e427
    movs r0, #0x4f
    strb r0, [r1]
    ldr r1, =0xe000ed23
    movs r0, #0x50
    strb r0, [r1]
    @ RXNE remains asserted until both exceptions are pending.
    ldr r1, =USART3
1:  ldr r0, [r1, #0x1c]
    tst r0, #32
    beq 1b
    ldr r1, =0xe000ed04
    mov r0, #(1<<26)
    str r0, [r1]
    cpsie i
    idle

.thumb_func
usart_irq:
    ldr r1, =USART3
    ldr r0, [r1, #0x24]
    b putc
.thumb_func
systick:
    movs r0, #'S'
    b putc

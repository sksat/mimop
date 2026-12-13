.include "common.inc"
vector 70, wake
start
    write RCC+0x58, 0x10000000
    write PWR, 0x302
    write RCC+0x90, 1
ready:
    ldr r1, [r0]
    tst r1, #2
    beq ready
    write RCC+0x4c, 4
    write GPIOC, 0xfffffffa
    write GPIOC+32, 0x88
    write RCC+0x88, 0xc00
    write RCC+0x5c, 1
    write EXTI, 0x80000000
    write ISER+8, 0x40
    ldr r4, =LPUART1
    @ RM0351 LPUART_BRR = round(256 * 32768 / 9600).
    write LPUART1+12, 874
    write LPUART1+8, 0x700000
    write LPUART1, 15
    send 'L'
    send 'P'
    wait_isr 64
    write SCR, 4
    wfi
    wait_isr 32
    ldr r1, [r4, #36]
    str r1, [r4, #40]
    write SCR, 0
    idle
.thumb_func
wake:
    write LPUART1+32, 0x100000
    bx lr

.include "common.inc"
vector 40, exti13
start
    vcp
    button
    write PWR, 0x202
    write SCR, 4
    write SYST+4, 65535
    write SYST+8, 0
    write SYST, 5
    @ USART2 cannot finish its idle frame in Stop2.
    wait_isr 64
again:
    wfi
    ldr r0, =RCC+8
    ldr r1, [r0]
    tst r1, #12
    bne wrong_clock
    send 'M'
    send 'S'
    send 'I'
    wait_isr 64
    b again
wrong_clock:
    send '?'
    b again
.thumb_func
exti13:
    write EXTI+20, 0x2000
    bx lr

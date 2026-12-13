.include "common.inc"
vector 40, exti13
start
    vcp
    button
    idle
.thumb_func
exti13:
    write EXTI+20, 0x2000
    send 'B'
    send '1'
    bx lr

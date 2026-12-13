.include "common.inc"
vector -1, systick
start
    vcp
    ldr r2, =message
next:
    ldrb r3, [r2], #1
    cbz r3, sleep
    wait_isr 128
    str r3, [r4, #40]
    b next
sleep:
    write SYST+4, 3999
    write SYST+8, 0
    write SYST, 7
    idle
.thumb_func
systick:
    adds r5, #1
    bx lr
message:
    .asciz "Hello from L476\r\n"

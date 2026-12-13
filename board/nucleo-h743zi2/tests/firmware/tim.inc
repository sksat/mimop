    ldr r0, =RCC
    movs r1, #2
    str r1, [r0, #0xe0]
    movs r1, #1
    str r1, [r0, #0xe8]
    ldr r0, =GPIOB
    str r1, [r0]
    ldr r0, =0xe000e100
    mov r1, #(1<<28)
    str r1, [r0]
    ldr r0, =0x40000000
.if MHz == 400
    movs r1, #199
.else
    movs r1, #63
.endif
    str r1, [r0, #40]
    movw r1, #999
    str r1, [r0, #44]
    movs r1, #1
    str r1, [r0, #20]
    movs r2, #0
    str r2, [r0, #16]
    str r1, [r0, #12]
    str r1, [r0]
    idle
.thumb_func
tim_irq:
    ldr r0, =0x40000000
    movs r1, #0
    str r1, [r0, #16]
    ldr r0, =GPIOB
    ldr r1, [r0, #20]
    eor r1, #1
    str r1, [r0, #20]
    bx lr

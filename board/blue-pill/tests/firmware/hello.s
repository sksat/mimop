.include "common.inc"
.text
.global reset
.thumb_func
reset:
    setup 69, 0x2008
    print_line
    systick 4095, 5
    ldr r5, =GPIOC
    mov r2, #PC13
    movs r3, #16
wait_wrap:
    ldr r1, [r4]
    tst r1, #(1 << 16)
    beq wait_wrap
    str r2, [r5, r3]
    eor r3, r3, #4 @ alternate BSRR and BRR
    b wait_wrap

.section .rodata
message: .asciz "hello, blue pill\r\n"

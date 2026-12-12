.include "common.inc"
.org 15 * 4
.word systick_isr
.text
.global reset
.thumb_func
reset:
    ldr r0, =RCC
    ldr r1, [r0]
    orr r1, r1, #(1 << 16)
    str r1, [r0]
wait_hse:
    ldr r1, [r0]
    tst r1, #(1 << 17)
    beq wait_hse
    ldr r2, =0x40022000
    movs r3, #0x12 @ enable prefetch and two wait states before raising HCLK
    str r3, [r2]
    ldr r2, =((7 << 18) | (1 << 16) | (4 << 8)) @ HSE x9, APB1 /2
    str r2, [r0, #4]
    orr r1, r1, #(1 << 24)
    str r1, [r0]
wait_pll:
    ldr r1, [r0]
    tst r1, #(1 << 25)
    beq wait_pll
    orr r2, r2, #2
    str r2, [r0, #4]
wait_switch:
    ldr r1, [r0, #4]
    and r1, r1, #12
    cmp r1, #8
    bne wait_switch
    ldr r0, =0xe000ed14
    ldr r1, [r0]
    orr r1, r1, #(1 << 9)
    str r1, [r0]
    setup 625, 0x2008
    print_line
    systick 511, 3
idle:
    wfi
    b idle

.thumb_func
systick_isr:
    toggle
    bx lr

.section .rodata
message: .asciz "72 MHz\r\n"

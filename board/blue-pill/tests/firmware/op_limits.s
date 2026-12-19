@ Runs 72 MHz from PLL with zero flash wait states and APB1 /1: both
@ outside RM0008 limits but executable, for the --op-limits policy tests.
.include "common.inc"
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
    ldr r2, =((7 << 18) | (1 << 16)) @ HSE x9, APB1 /1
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
    setup 625, 0x2008
    print_line
idle:
    wfi
    b idle

.section .rodata
message: .asciz "72 MHz\r\n"

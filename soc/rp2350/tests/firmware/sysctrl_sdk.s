.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
.word 0x20080000
.word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r0, =0x40022000
    ldr r1, =0x0000c000
    str r1, [r0]
    ldr r0, =0x40023000
    str r1, [r0]
    ldr r0, =0x40020008
reset_wait:
    ldr r2, [r0]
    ands r2, r1
    cmp r2, r1
    bne reset_wait

    ldr r0, =0x40010084
    movs r1, #0
    str r1, [r0]
    ldr r0, =0x40048000
    ldr r1, =0xaa0
    str r1, [r0]
    movs r1, #1
    str r1, [r0, #12]
    ldr r4, =0x20001000
    str r1, [r4]
    ldr r0, =0x4004a000
    ldr r1, =0x00fab000
    str r1, [r0]
    ldr r0, =0x40048004
    ldr r1, =0x80000000
xosc_wait:
    ldr r2, [r0]
    tst r2, r1
    beq xosc_wait
    movs r1, #2
    str r1, [r4]

    ldr r0, =0x4001303c
    movs r1, #1
    str r1, [r0]
    ldr r0, =0x40010044
sys_ref_wait:
    ldr r2, [r0]
    cmp r2, #1
    bne sys_ref_wait
    ldr r0, =0x40013030
    movs r1, #3
    str r1, [r0]
    ldr r0, =0x40010038
ref_rosc_wait:
    ldr r2, [r0]
    cmp r2, #1
    bne ref_rosc_wait

    ldr r0, =0x40050000
    movs r1, #1
    str r1, [r0]
    movs r1, #125
    str r1, [r0, #8]
    ldr r2, =0x40053004
    movs r1, #0x21
    str r1, [r2]
    ldr r1, =0x80000000
pll_sys_wait:
    ldr r2, [r0]
    tst r2, r1
    beq pll_sys_wait
    ldr r1, =0x00052000
    str r1, [r0, #12]
    ldr r2, =0x40053004
    movs r1, #8
    str r1, [r2]

    ldr r0, =0x40058000
    movs r1, #1
    str r1, [r0]
    movs r1, #120
    str r1, [r0, #8]
    ldr r2, =0x4005b004
    movs r1, #0x21
    str r1, [r2]
    ldr r1, =0x80000000
pll_usb_wait:
    ldr r2, [r0]
    tst r2, r1
    beq pll_usb_wait
    ldr r1, =0x00056000
    str r1, [r0, #12]
    ldr r2, =0x4005b004
    movs r1, #8
    str r1, [r2]

    ldr r0, =0x40010030
    movs r1, #2
    str r1, [r0]
    ldr r0, =0x40010038
ref_xosc_wait:
    ldr r2, [r0]
    cmp r2, #4
    bne ref_xosc_wait
    ldr r0, =0x4001003c
    movs r1, #1
    str r1, [r0]
    ldr r0, =0x40010044
sys_pll_wait:
    ldr r2, [r0]
    cmp r2, #2
    bne sys_pll_wait

    ldr r0, =0x40010060
    movw r1, #0x800
    str r1, [r0]
    ldr r0, =0x4001006c
    str r1, [r0]
    ldr r0, =0x40010054
    str r1, [r0]
    ldr r0, =0x40010048
    str r1, [r0]
    ldr r0, =0x4001004c
    ldr r1, =0x10000
    str r1, [r0]

    ldr r0, =0x40108000
    movs r3, #6
tick_next:
    movs r1, #12
    str r1, [r0, #4]
    movs r1, #1
    str r1, [r0]
tick_wait:
    ldr r2, [r0]
    tst r2, #2
    beq tick_wait
    adds r0, #12
    subs r3, #1
    bne tick_next

    ldr r0, =0x40023000
    ldr r1, =0x1fffffff
    str r1, [r0]
    ldr r0, =0x40020008
all_done_wait:
    ldr r2, [r0]
    cmp r2, r1
    bne all_done_wait
    movs r1, #3
    str r1, [r4]
done:
    b done

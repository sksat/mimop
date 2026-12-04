@ Blink toggle: sets up GPIO25 (LED), then toggles it using GPIO_OUT_XOR
@ in a loop with a ~500ms delay (at 125 MHz sys_clk).
@
@ Delay calculation:
@   500ms × 125 MHz = 62,500,000 cycles
@   Inner loop: subs + bne = 2 cycles/iteration
@   62,500,000 / 2 = 31,250,000 iterations
@
@ Register map:
@   RESETS_BASE     = 0x4000C000
@   RESET_DONE      = RESETS_BASE + 0x08
@   IO_BANK0_BASE   = 0x40014000
@   GPIO25_CTRL     = IO_BANK0_BASE + 25*8 + 4 = 0x400140CC
@   SIO_BASE        = 0xD0000000
@   GPIO_OE_SET     = SIO_BASE + 0x024
@   GPIO_OUT_SET    = SIO_BASE + 0x014
@   GPIO_OUT_XOR    = SIO_BASE + 0x01C

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ Step 1: Release all 25 peripherals, then poll RESET_DONE
    ldr  r1, =0x4000C000    @ RESET
    movs r0, #0
    str  r0, [r1, #0]
    ldr  r1, =0x4000C008    @ RESET_DONE
    ldr  r2, =0x01FFFFFF
poll_resets:
    ldr  r0, [r1, #0]
    cmp  r0, r2
    bne  poll_resets

    @ Step 2: Set GPIO25 function to SIO (function 5)
    ldr  r1, =0x400140CC    @ GPIO25_CTRL
    movs r0, #5
    str  r0, [r1, #0]

    @ Step 3: Set GPIO25 as output
    ldr  r1, =0xD0000024    @ GPIO_OE_SET
    movs r0, #1
    lsls r0, r0, #25
    str  r0, [r1, #0]

    @ Step 4: Set GPIO25 high initially (LED on)
    ldr  r1, =0xD0000014    @ GPIO_OUT_SET
    str  r0, [r1, #0]       @ R0 still = 1<<25

    @ Step 5: Toggle LED in a loop with ~500ms delay
    ldr  r4, =0xD000001C    @ GPIO_OUT_XOR
    movs r5, #1
    lsls r5, r5, #25        @ bit 25

blink_loop:
    @ ~500ms delay at 125 MHz (31,250,000 iterations × 2 cycles)
    ldr  r2, =31250000
delay:
    subs r2, r2, #1
    bne  delay

    @ Toggle GPIO25
    str  r5, [r4, #0]

    b    blink_loop

.pool

@ Simplified blink: poll RESET_DONE, configure GPIO25 (LED), set output high.
@ Mimics the core sequence of pico-sdk gpio_init() + gpio_set_dir() + gpio_put().
@
@ Register map:
@   RESETS_BASE     = 0x4000C000
@   RESET_DONE      = RESETS_BASE + 0x08
@   IO_BANK0_BASE   = 0x40014000
@   GPIO25_CTRL     = IO_BANK0_BASE + 25*8 + 4 = 0x400140CC
@   SIO_BASE        = 0xD0000000
@   GPIO_OE_SET     = SIO_BASE + 0x024
@   GPIO_OUT_SET    = SIO_BASE + 0x014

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
    movs r0, #5             @ SIO function
    str  r0, [r1, #0]

    @ Step 3: Set GPIO25 as output (GPIO_OE_SET)
    ldr  r1, =0xD0000024    @ SIO GPIO_OE_SET
    movs r0, #1
    lsls r0, r0, #25        @ bit 25
    str  r0, [r1, #0]

    @ Step 4: Set GPIO25 high (GPIO_OUT_SET)
    ldr  r1, =0xD0000014    @ SIO GPIO_OUT_SET
    str  r0, [r1, #0]       @ R0 still = 1<<25

    @ Step 5: Mark done by storing marker to SRAM
    ldr  r1, =0x20010000
    movs r0, #0xAA
    str  r0, [r1, #0]

    @ Infinite loop
    b    .

.pool

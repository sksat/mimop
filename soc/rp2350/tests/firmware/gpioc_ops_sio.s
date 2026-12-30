@ SIO MMIO twin of `gpioc_ops.c` and `gpioc_ops_startup.s` — Phase R-4 coproc Step 1.
@
@ Performs the same logical GPIO sequence as `gpioc_ops.c` and `gpioc_ops_startup.s`, but each
@ GPIO coprocessor operation is replaced by the SIO register store(s)
@ pico-sdk `hardware/gpio_coproc.h` documents as its equivalent
@ ("Equivalent to sio_hw->gpio_... = x"). Single-bit operations become
@ SET/CLR/XOR stores of `1 << (pin % 32)` to the lo or hi register.
@ Read-back register assignment matches `gpioc_ops.c` and `gpioc_ops_startup.s`.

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
    @ Same CPACR / FUNCSEL setup as gpioc_ops_startup.s
    ldr  r0, =0xE000ED88
    ldr  r1, [r0]
    orr  r1, r1, #3
    str  r1, [r0]
    movs r1, #5
    ldr  r0, =0x40028004
    movs r2, #8
1:  str  r1, [r0], #8
    subs r2, r2, #1
    bne  1b
    ldr  r0, =0x400280CC
    str  r1, [r0]
    ldr  r0, =0x40028104
    movs r2, #4
2:  str  r1, [r0], #8
    subs r2, r2, #1
    bne  2b
    @ §9.7 Both input registers are sampled, so enable all 48 pads.
    ldr  r0, =0x40038004
    movs r1, #0x56
    movs r2, #48
3:  str  r1, [r0], #4
    subs r2, r2, #1
    bne  3b

    ldr  r3, =0xD0000000            @ SIO base
    movs r1, #0xFF                  @ gpio_oe = 0xFF
    str  r1, [r3, #0x30]
    movs r1, #0x0F                  @ gpio_hi_oe_set = 0x0F
    str  r1, [r3, #0x3C]
    mov.w r1, #0x2000000            @ gpio_oe_set = 1 << 25
    str  r1, [r3, #0x38]
    movs r1, #0x55                  @ gpio_out = 0x55
    str  r1, [r3, #0x10]
    movs r1, #0x0F                  @ gpio_togl = 0x0F
    str  r1, [r3, #0x28]
    mov.w r1, #0x100                @ gpio_set = 0x100
    str  r1, [r3, #0x18]
    movs r1, #2                     @ gpio_clr = 0x2
    str  r1, [r3, #0x20]
    movs r1, #3                     @ gpio_hi_out = 0x3
    str  r1, [r3, #0x14]
    movs r1, #0x80                  @ gpio_togl = 0x80; gpio_hi_togl = 4
    str  r1, [r3, #0x28]
    movs r2, #4
    str  r2, [r3, #0x2C]
    mov.w r1, #0x2000000            @ gpio_set = 1 << 25
    str  r1, [r3, #0x18]
    movs r1, #4                     @ gpio_togl = 1 << 2
    str  r1, [r3, #0x28]
    movs r1, #0x10                  @ gpio_clr = 1 << 4
    str  r1, [r3, #0x20]
    movs r1, #4                     @ gpio_hi_clr = 1 << (34 - 32)
    str  r1, [r3, #0x24]
    movs r1, #0                     @ gpio_set = 0 << 5
    str  r1, [r3, #0x18]
    movs r1, #0x40                  @ gpio_clr = 1 << 6
    str  r1, [r3, #0x20]
    movs r1, #8                     @ gpio_hi_togl = 1 << (35 - 32)
    str  r1, [r3, #0x2C]
    movs r1, #0x10                  @ gpio_hi_set = 0x10
    str  r1, [r3, #0x1C]
    movs r1, #0x08                  @ gpio_clr = 0x08
    str  r1, [r3, #0x20]
    movs r1, #0x80                  @ gpio_oe_togl = 0x80
    str  r1, [r3, #0x48]
    movs r1, #0x40                  @ gpio_oe_clr = 0x40; gpio_hi_oe_clr = 1
    str  r1, [r3, #0x40]
    movs r2, #1
    str  r2, [r3, #0x44]
    movs r1, #8                     @ gpio_oe_clr = 1 << 3
    str  r1, [r3, #0x40]
    movs r1, #0x80                  @ gpio_oe_togl = 1 << 7
    str  r1, [r3, #0x48]
    movs r1, #2                     @ gpio_hi_oe_clr = 1 << (33 - 32)
    str  r1, [r3, #0x44]
    movs r1, #1                     @ gpio_hi_oe_set = 1 << (32 - 32)
    str  r1, [r3, #0x3C]
    movs r1, #2                     @ gpio_hi_oe_togl = 0x2
    str  r1, [r3, #0x4C]

    ldr  r4, [r3, #0x10]            @ gpio_out
    ldr  r5, [r3, #0x14]            @ gpio_hi_out
    ldr  r6, [r3, #0x30]            @ gpio_oe
    ldr  r7, [r3, #0x34]            @ gpio_hi_oe
    ldr  r8, [r3, #0x10]
    ldr  r9, [r3, #0x14]
    ldr  r10, [r3, #0x04]           @ gpio_in
    ldr  r11, [r3, #0x08]           @ gpio_hi_in
    ldr  r12, [r3, #0x04]
    ldr  lr, [r3, #0x08]
    ldr  r0, =0x600D600D
done:
    b    done

@ pico-sdk 2.3.1 hardware/gpio_coproc.h supplies the GPIOC operations in
@ gpioc_ops.c. Startup preserves the register read-back contract shared with
@ gpioc_ops_sio.s.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
.global gpioc_vectors
gpioc_vectors:
    .word 0x20080000                @ initial SP (top of 520KB SRAM)
    .word reset_handler + 1         @ reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ CPACR.CP0 = 0b11 (full access), read-modify-write
    ldr  r0, =0xE000ED88
    ldr  r1, [r0]
    orr  r1, r1, #3
    str  r1, [r0]
    @ FUNCSEL = 5 (SIO) for GPIO0-7, GPIO25 and GPIO32-35
    movs r1, #5
    ldr  r0, =0x40028004            @ IO_BANK0 GPIO0_CTRL
    movs r2, #8
1:  str  r1, [r0], #8
    subs r2, r2, #1
    bne  1b
    ldr  r0, =0x400280CC            @ GPIO25_CTRL
    str  r1, [r0]
    ldr  r0, =0x40028104            @ GPIO32_CTRL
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

    bl   gpioc_run
    ldr  r3, =gpioc_readbacks
    ldm  r3, {r4-r11}
    ldr  r12, [r3, #32]
    ldr  lr, [r3, #36]
    ldr  r0, =0x600D600D
.global done
.thumb_func
done:
    b    done

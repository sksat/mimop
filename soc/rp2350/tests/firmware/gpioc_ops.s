@ RP2350 GPIO coprocessor (GPIOC, CP0) exercise — Phase R-4 coproc Step 1.
@
@ Drives the SIO GPIO registers only through the GPIO coprocessor, using
@ the exact asm templates of pico-sdk `hardware/gpio_coproc.h` (function
@ name in each comment). `gpioc_ops_sio.s` performs the same logical
@ sequence with plain SIO MMIO stores; the E2E tests require both to leave
@ identical SIO / resolved-GPIO state and identical read-backs.
@
@ Read-backs on exit: r4 = lo_out, r5 = hi_out, r6 = lo_oe, r7 = hi_oe,
@ r8:r9 = hilo_out, r10:r11 = hilo_in, r12 = lo_in, lr = hi_in,
@ r0 = 0x600D600D (done sentinel).

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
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

    movs r1, #0xFF                  @ gpioc_lo_oe_put(0xFF)
    mcr  p0, #0, r1, c0, c4
    movs r1, #0x0F                  @ gpioc_hi_oe_set(0x0F)
    mcr  p0, #2, r1, c0, c5
    movs r1, #25                    @ gpioc_bit_oe_set(25)
    mcr  p0, #6, r1, c0, c4
    movs r1, #0x55                  @ gpioc_lo_out_put(0x55)
    mcr  p0, #0, r1, c0, c0
    movs r1, #0x0F                  @ gpioc_lo_out_xor(0x0F)
    mcr  p0, #1, r1, c0, c0
    mov.w r1, #0x100                @ gpioc_lo_out_set(0x100)
    mcr  p0, #2, r1, c0, c0
    movs r1, #2                     @ gpioc_lo_out_clr(0x2)
    mcr  p0, #3, r1, c0, c0
    movs r1, #3                     @ gpioc_hi_out_put(0x3)
    mcr  p0, #0, r1, c0, c1
    movs r1, #0x80                  @ gpioc_hilo_out_xor(0x80 | 4 << 32)
    movs r2, #4
    mcrr p0, #1, r1, r2, c0
    movs r1, #25                    @ gpioc_bit_out_set(25)
    mcr  p0, #6, r1, c0, c0
    movs r1, #2                     @ gpioc_bit_out_xor(2)
    mcr  p0, #5, r1, c0, c0
    movs r1, #4                     @ gpioc_bit_out_clr(4)
    mcr  p0, #7, r1, c0, c0
    movs r1, #34                    @ gpioc_bit_out_put(34, 0)
    movs r2, #0
    mcrr p0, #4, r1, r2, c0
    movs r1, #5                     @ gpioc_bit_out_set2(5, 0)
    mcrr p0, #6, r1, r2, c0
    movs r1, #6                     @ gpioc_bit_out_clr2(6, 1)
    movs r2, #1
    mcrr p0, #7, r1, r2, c0
    movs r1, #35                    @ gpioc_bit_out_xor2(35, 1)
    mcrr p0, #5, r1, r2, c0
    movs r1, #0x10                  @ gpioc_index_out_set(1, 0x10)
    movs r2, #1
    mcrr p0, #10, r1, r2, c0
    movs r1, #0x08                  @ gpioc_index_out_clr(0, 0x08)
    movs r2, #0
    mcrr p0, #11, r1, r2, c0
    movs r1, #0x80                  @ gpioc_index_oe_xor(0, 0x80)
    mcrr p0, #9, r1, r2, c4
    movs r1, #0x40                  @ gpioc_hilo_oe_clr(0x40 | 1 << 32)
    movs r2, #1
    mcrr p0, #3, r1, r2, c4
    movs r1, #3                     @ gpioc_bit_oe_put(3, 0)
    movs r2, #0
    mcrr p0, #4, r1, r2, c4
    movs r1, #7                     @ gpioc_bit_oe_xor(7)
    mcr  p0, #5, r1, c0, c4
    movs r1, #33                    @ gpioc_bit_oe_clr(33)
    mcr  p0, #7, r1, c0, c4
    movs r1, #32                    @ gpioc_bit_oe_set2(32, 1)
    movs r2, #1
    mcrr p0, #6, r1, r2, c4
    movs r1, #2                     @ gpioc_hi_oe_xor(0x2)
    mcr  p0, #1, r1, c0, c5

    mrc  p0, #0, r4, c0, c0         @ gpioc_lo_out_get()
    mrc  p0, #0, r5, c0, c1         @ gpioc_hi_out_get()
    mrc  p0, #0, r6, c0, c4         @ gpioc_lo_oe_get()
    mrc  p0, #0, r7, c0, c5         @ gpioc_hi_oe_get()
    mrrc p0, #0, r8, r9, c0         @ gpioc_hilo_out_get()
    mrrc p0, #0, r10, r11, c8       @ gpioc_hilo_in_get()
    mrc  p0, #0, r12, c0, c8        @ gpioc_lo_in_get()
    mrc  p0, #0, lr, c0, c9         @ gpioc_hi_in_get()
    ldr  r0, =0x600D600D
done:
    b    done

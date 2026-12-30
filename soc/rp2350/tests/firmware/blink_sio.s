@ RP2350 LED blink via SIO — Phase R-2 vertical-slice firmware.
@
@ Configures GPIO25 (Pico 2 LED) for SIO control, drives it high, then
@ toggles it forever with a short delay loop. Register addresses are
@ RP2350-specific (datasheet §3.1.11):
@   IO_BANK0 base        = 0x40028000 (GPIO25_CTRL at +0x0CC)
@   SIO GPIO_OUT_SET     = 0xD0000018  (lo/hi interleaved layout —
@   SIO GPIO_OUT_XOR     = 0xD0000028   offsets differ from RP2040!)
@   SIO GPIO_OE_SET      = 0xD0000038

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
    @ GPIO25 FUNCSEL = 5 (SIO)
    ldr  r1, =0x400280CC            @ IO_BANK0 GPIO25_CTRL
    movs r0, #5
    str  r0, [r1]
    ldr  r1, =0x40038068            @ §9.7 GPIO25 IE, clear ISO
    movs r0, #0x56
    str  r0, [r1]
    @ GPIO25 output enable
    ldr  r0, =(1 << 25)
    ldr  r1, =0xD0000038            @ SIO GPIO_OE_SET
    str  r0, [r1]
    @ LED on
    ldr  r1, =0xD0000018            @ SIO GPIO_OUT_SET
    str  r0, [r1]
blink:
    movw r2, #200
delay:
    subs r2, r2, #1
    bne  delay
    ldr  r1, =0xD0000028            @ SIO GPIO_OUT_XOR
    str  r0, [r1]
    b    blink

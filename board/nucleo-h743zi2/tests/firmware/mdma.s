.include "common.inc"
.pushsection .vectors,"a",%progbits
.org (16+122)*4
.word mdma_irq
.popsection
.equ AXI, 0x24000000
.equ DTCM, 0x20000000
.equ SRAM1, 0x30000000
.equ TCR, 0x700c0aaa
    vcp 556
    ldr r0, =RCC
    movs r1,#1
    str r1,[r0,#0xd4]
    ldr r0, =0xe000e10c
    mov r1,#(1<<26)
    str r1,[r0]
    ldr r4, =0x52000040
    ldr r0, =TCR
    str r0,[r4,#16]
    movs r0,#4
    str r0,[r4,#20]
    adr r0, message
    str r0,[r4,#24]
    ldr r0, =AXI
    str r0,[r4,#28]
    adr r0, first
    str r0,[r4,#36]
    ldr r0, =0x10005
    str r0,[r4,#12]
    idle
.thumb_func
mdma_irq:
    movs r0,#2
    str r0,[r4,#4]
    ldr r0, =SRAM1
    b puts
.balign 8
first:
    .word TCR,4,AXI,DTCM,0,second,0x20000,0,0,0
second:
    .word TCR,4,DTCM,SRAM1,0,0,0x10000,0,0,0
message:
    .ascii "MDMA"

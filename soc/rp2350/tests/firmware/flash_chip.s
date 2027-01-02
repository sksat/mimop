@ Reads the identity of the QSPI flash, programs a word at its start and looks where the
@ word shows again. cli/tests/flash_chips.rs reads the results.

.syntax unified
.cpu cortex-m33
.thumb

.equ ID, 0x20010000                 @ the three bytes that 9Fh returns
.equ MIRRORS, 0x20010004            @ the word at 0, 1, 2, 4 and 8 MiB, without and with the cache
.equ QMI, 0x400D0000                @ DIRECT_CSR, DIRECT_TX, DIRECT_RX

.section .vectors, "ax"
.align 8
    .word 0x20020000
    .word reset + 1
    .rept 66
    .word fault + 1
    .endr

.text
.thumb_func
fault:
    b .

.macro send name, length
    ldr r0, =\name
    mov r1, #\length
    bl transfer
.endm

.thumb_func
reset:
    ldr r4, =QMI
    ldr r5, =30 << 22 | 1           @ CLKDIV, EN
    str r5, [r4]
    send read_id, 4
    bic r2, #0xFF000000
    ldr r0, =ID
    str r2, [r0]
    send write_enable, 1
    send erase, 4
    bl ready
    send write_enable, 1
    send program, 8
    bl ready
    mov r0, #0
    str r0, [r4]
    ldr r0, =MIRRORS
    mov r1, #0x14000000
    bl mirrors
    mov r1, #0x18000000             @ invalidates each cache line by set and way
    mov r2, #16 << 10
1:  subs r2, #8
    strb r2, [r1, r2]
    bne 1b
    dsb
    mov r1, #0x10000000
    bl mirrors
    b .

.thumb_func
mirrors:
    ldr r3, [r1]
    str r3, [r0], #4
    mov r2, #1 << 20
1:  ldr r3, [r1, r2]
    str r3, [r0], #4
    lsls r2, #1
    cmp r2, #1 << 24
    bne 1b
    bx lr

@ Sends r1 bytes at r0. Returns the last four that came back in r2.
.thumb_func
transfer:
    orr r3, r5, #1 << 2             @ ASSERT_CS0N
    str r3, [r4]
1:  ldrb r3, [r0], #1
    orr r3, #1 << 19                @ OE
    str r3, [r4, #4]
2:  ldr r3, [r4]
    tst r3, #1 << 11                @ TXEMPTY
    beq 2b
    tst r3, #1 << 1                 @ BUSY
    bne 2b
    ldr r3, [r4, #8]
    orr r2, r3, r2, lsl #8
    subs r1, #1
    bne 1b
    str r5, [r4]
    bx lr

.thumb_func
ready:
    push {r6, lr}
1:  send read_status, 2
    tst r2, #1                      @ BUSY
    bne 1b
    pop {r6, pc}

read_id: .byte 0x9F, 0, 0, 0
write_enable: .byte 0x06
erase: .byte 0x20, 0, 0, 0
program: .byte 0x02, 0, 0, 0, 0xEF, 0xBE, 0xAD, 0xDE
read_status: .byte 0x05, 0
.align 2
.ltorg

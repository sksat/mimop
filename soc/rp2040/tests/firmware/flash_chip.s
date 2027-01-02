@ Reads the identity of the QSPI flash, programs a word at its start and looks where the
@ word shows again. cli/tests/flash_chips.rs reads the results.

.syntax unified
.cpu cortex-m0plus
.thumb

.equ ID, 0x20010000                 @ the three bytes that 9Fh returns
.equ MIRRORS, 0x20010004            @ the word at 0, 1, 2, 4 and 8 MiB, without and with the cache
.equ SSI, 0x18000000
.equ QSPI_SS, 0x4001800C

.section .vectors, "ax"
.align 8
    .word 0x20020000
    .word reset + 1
    .rept 46
    .word fault + 1
    .endr

.text
.thumb_func
fault:
    b .

.macro poke address, value
    ldr r0, =\address
    ldr r1, =\value
    str r1, [r0]
.endm

.thumb_func
reset:
    poke SSI + 0x08, 0              @ SSIENR
    poke SSI + 0x00, 7 << 16        @ CTRLR0: 8 bits, transmit and receive
    poke SSI + 0x14, 4              @ BAUDR
    poke SSI + 0x10, 1              @ SER
    poke SSI + 0x08, 1
    ldr r0, =read_id
    movs r1, #4
    bl transfer
    lsls r2, #8
    lsrs r2, #8
    ldr r0, =ID
    str r2, [r0]
    ldr r0, =write_enable
    movs r1, #1
    bl transfer
    ldr r0, =erase
    movs r1, #4
    bl transfer
    bl ready
    ldr r0, =write_enable
    movs r1, #1
    bl transfer
    ldr r0, =program
    movs r1, #8
    bl transfer
    bl ready
    poke SSI + 0x08, 0
    poke SSI + 0x00, 31 << 16 | 3 << 8  @ 32 bits, 03h for each read
    poke SSI + 0x04, 0
    poke SSI + 0xF4, 3 << 24 | 2 << 8 | 6 << 2
    poke SSI + 0x08, 1
    poke QSPI_SS, 0
    ldr r0, =MIRRORS
    ldr r1, =0x13000000
    bl mirrors
    ldr r2, =0x14000004             @ XIP FLUSH
    movs r1, #1
    str r1, [r2]
    ldr r1, [r2]                    @ waits for the end
    ldr r1, =0x10000000
    bl mirrors
    b .

.thumb_func
mirrors:
    ldr r3, [r1]
    stmia r0!, {r3}
    ldr r2, =1 << 20
1:  ldr r3, [r1, r2]
    stmia r0!, {r3}
    lsls r2, #1
    lsrs r3, r2, #24
    beq 1b
    bx lr

@ Sends r1 bytes at r0. Returns the last four that came back in r2.
.thumb_func
transfer:
    push {r4, r5, lr}
    ldr r3, =QSPI_SS
    ldr r4, =2 << 8                 @ low
    str r4, [r3]
    ldr r4, =SSI + 0x60             @ DR0
    ldr r5, =SSI + 0x24             @ RXFLR
    movs r2, #0
1:  ldrb r3, [r0]
    str r3, [r4]
2:  ldr r3, [r5]
    cmp r3, #0
    beq 2b
    ldr r3, [r4]
    lsls r2, #8
    orrs r2, r3
    adds r0, #1
    subs r1, #1
    bne 1b
    ldr r3, =QSPI_SS
    ldr r4, =3 << 8                 @ high
    str r4, [r3]
    pop {r4, r5, pc}

.thumb_func
ready:
    push {lr}
1:  ldr r0, =read_status
    movs r1, #2
    bl transfer
    lsrs r2, #1                     @ BUSY
    bcs 1b
    pop {pc}

read_id: .byte 0x9F, 0, 0, 0
write_enable: .byte 0x06
erase: .byte 0x20, 0, 0, 0
program: .byte 0x02, 0, 0, 0, 0xEF, 0xBE, 0xAD, 0xDE
read_status: .byte 0x05, 0
.align 2
.ltorg

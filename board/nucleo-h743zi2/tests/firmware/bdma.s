.include "common.inc"
.equ LP, 0x58000c00
    vcp 556
    ldr r0, =RCC
    ldr r1, =0x20000e
    str r1, [r0,#0xe0]
    mov r1, #(32<<20)
    str r1, [r0,#40]
    ldr r1, =0x1ff0400
    str r1, [r0,#44]
    ldr r2, =0x200c7
    str r2, [r0,#64]
    movw r2, #(1235<<3)
    str r2, [r0,#68]
    orr r1, #256
    str r1, [r0,#44]
    ldr r1, =0x10000001
    str r1, [r0]
    movs r1,#2
    str r1,[r0,#88]
    movs r1,#8
    str r1,[r0,#244]
    ldr r0, =GPIOB
    ldr r1,[r0]
    bic r1,#0xf000
    orr r1,#0xa000
    str r1,[r0]
    mov r1,#0x88000000
    str r1,[r0,#0x20]
    ldr r0, =LP
    movw r1,#12345
    str r1,[r0,#12]
    movs r1,#128
    str r1,[r0,#8]
    movs r1,#9
    str r1,[r0]
    ldr r4, =0x38000000
    ldr r5, =0x38800000
    ldr r1, =0x414d4442
    str r1,[r4]
    ldr r6, =0x58025800
    movs r1,#10
    str r1,[r6]
    ldr r6, =0x58025400
    adds r0,#40
    str r0,[r6,#16]
    str r4,[r6,#20]
    movs r1,#4
    str r1,[r6,#12]
    movs r0,#0x91
    str r0,[r6,#8]
    str r4,[r6,#36]
    str r5,[r6,#40]
    str r1,[r6,#32]
    movw r0,#0x40c1
    str r0,[r6,#28]
1:  ldr r0,[r6]
    and r0,#0x22
    cmp r0,#0x22
    bne 1b
    mov r0,r5
    bl puts
    idle

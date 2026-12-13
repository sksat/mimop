.thumb_func
hex:
    push {r4,lr}
    bl digits
    movs r0, #32
    pop {r4,lr}
    b putc
.thumb_func
digits:
    push {r4-r6,lr}
    mov r4, r0
    movs r5, #8
    ldr r6, =alphabet
1:  lsrs r0, r4, #28
    ldrb r0, [r6, r0]
    bl putc
    lsls r4, #4
    subs r5, #1
    bne 1b
    pop {r4-r6,pc}
.section .rodata
alphabet: .ascii "0123456789ABCDEF"

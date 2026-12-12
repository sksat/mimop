.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r5, =buffer
loop:
    bl leaf
    bl nonleaf
    b loop
.thumb_func
leaf:
    push {r4-r7, lr}
    sub sp, #16
    movs r4, #7
    str r4, [sp, #0]
    ldr r6, [sp, #0]
    str r6, [r5, #0]
    add sp, #16
    pop {r4-r7, pc}
.thumb_func
nonleaf:
    push {r4-r7, lr}
    sub sp, #16
    ldr r4, [r5, #0]
    str r4, [sp, #4]
    bl leaf
    ldr r7, [sp, #4]
    str r7, [r5, #4]
    add sp, #16
    pop {r4-r7, pc}
.section .data, "aw", %progbits
.align 2
buffer:
    .space 16

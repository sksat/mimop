.syntax unified
.cpu cortex-m4
.fpu fpv4-sp-d16
.thumb

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.word 0
.word hard_fault + 1
.rept 7
.word 0
.endr
.word svc_handler + 1
.word 0
.word 0
.word pendsv_handler + 1
.word 0

.section .text, "ax", %progbits
.thumb_func
reset:
    ldr r0, =0xe000ed88
    ldr r1, =0x00f00000
    str r1, [r0]
    svc #0
    b .

.thumb_func
hard_fault:
    bkpt #0

.thumb_func
svc_handler:
    ldr r0, =0x20001000
    msr psp, r0
    ldr lr, =0xfffffffd
    bx lr

.thumb_func
pendsv_handler:
    mrs r0, psp
    tst lr, #0x10
    it eq
    vstmdbeq r0!, {s16-s31}
    ldr r3, =0x20003010
    ldr r2, [r3]
    cmp r2, #0
    bne restore_a
    movs r2, #1
    str r2, [r3]
    ldr r0, =0x20002000
    b restore_context
restore_a:
    ldr r0, =0x20000f78
restore_context:
    vldmia r0!, {s16-s31}
    msr psp, r0
    ldr lr, =0xffffffed
    bx lr
    .ltorg

.org 0x80
.thumb_func
task_a:
    movs r0, #0x11
    vmov s0, r0
    vmov s16, r0
    ldr r1, =0xe000ed04
    ldr r2, =0x10000000
    str r2, [r1]
    vmov r0, s0
    vmov r1, s16
    ldr r2, =0x20003008
    str r0, [r2]
    str r1, [r2, #4]
    bkpt #2
    .ltorg

.org 0xc0
.thumb_func
task_b:
    vmov r0, s0
    vmov r1, s16
    ldr r2, =0x20003000
    str r0, [r2]
    str r1, [r2, #4]
    ldr r1, =0xe000ed04
    ldr r2, =0x10000000
    str r2, [r1]
    b .
    .ltorg

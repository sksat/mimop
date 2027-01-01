.syntax unified
.thumb
.word 0x20040000, reset
.thumb_func
reset:
    movs r1, #1
    ldr r2, =0x20000000
#ifdef uarte_dma
    ldr r0, =0x40002000
    movs r3, #6
    str r3, [r0, #0x508]
    movs r3, #8
    str r3, [r0, #0x500]
    ldr r3, =0x10000000
    str r3, [r0, #0x524]
    str r2, [r0, #0x544]
    movs r3, #16
    str r3, [r0, #0x548]
1:  str r1, [r0, #8]
2:  ldr r3, [r0, #0x120]
    cbz r3, 3f
    movs r3, #0
    str r3, [r0, #0x120]
    b 1b
3:  b 2b
#elif defined(radio)
    ldr r0, =0x40001000
    str r2, [r0, #0x504]
    ldr r3, =0x31010
    str r3, [r0, #0x518]
    movs r3, #33
    str r3, [r0, #0x200]
    str r1, [r0]
#endif
4:  adds r1, #1
    b 4b

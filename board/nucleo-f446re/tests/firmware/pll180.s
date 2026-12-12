.syntax unified
.cpu cortex-m4
.thumb
.equ RCC, 0x40023800
.equ PWR, 0x40007000
.equ FLASH_ACR, 0x40023c00
.equ GPIOA, 0x40020000
.equ USART2, 0x40004400
.equ BRR, (45000000 + 57600) / 115200

.section .vectors, "a", %progbits
.word 0x20020000
.word reset
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC
    ldr r1, =(1 << 28) | (1 << 17) @ PWR, USART2
    str r1, [r0, #0x40]
    movs r1, #1
    str r1, [r0, #0x30]
    ldr r2, =PWR
    mov r3, #0xc000 @ VOS scale 1
    str r3, [r2]
    ldr r1, =(2 << 28) | (8 << 24) | (180 << 6) | 8 @ HSI / 8 * 180 / 2
    str r1, [r0, #4]
    ldr r1, [r0]
    orr r1, #(1 << 24)
    str r1, [r0]
1:  ldr r1, [r0]
    tst r1, #(1 << 25)
    beq 1b
.ifndef NO_OVERDRIVE
    orr r3, #(1 << 16)
    str r3, [r2]
2:  ldr r1, [r2, #4]
    tst r1, #(1 << 16)
    beq 2b
    orr r3, #(1 << 17)
    str r3, [r2]
3:  ldr r1, [r2, #4]
    tst r1, #(1 << 17)
    beq 3b
.endif
    ldr r2, =FLASH_ACR
    movs r1, #5
    str r1, [r2]
    ldr r1, =(5 << 10) | (4 << 13) @ APB1 /4, APB2 /2
    str r1, [r0, #8]
    orr r1, #2
    str r1, [r0, #8]
4:  ldr r1, [r0, #8]
    and r1, #12
    cmp r1, #8
    bne 4b

    ldr r0, =GPIOA
    movs r1, #(2 << 4)
    str r1, [r0]
    mov r1, #(7 << 8)
    str r1, [r0, #0x20]
    ldr r0, =USART2
    movw r1, #BRR
    str r1, [r0, #8]
    ldr r1, =(1 << 13) | (1 << 3)
    str r1, [r0, #12]
    ldr r2, =msg
5:  ldrb r3, [r2], #1
    cbz r3, done
6:  ldr r1, [r0]
    tst r1, #128
    beq 6b
    str r3, [r0, #4]
    b 5b
done:
    b done
.section .rodata
msg: .asciz "180\r\n"

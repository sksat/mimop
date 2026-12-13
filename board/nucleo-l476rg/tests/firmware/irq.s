.include "common.inc"
.equ TIM6, 0x40001000
vector -1, systick
vector 54, tim6_irq
start
    write RCC+0x4c, 1
    write GPIOA, 0xabfff7ff
    write RCC+0x58, 16
    write ISER+4, 0x400000
    @ Half-period offset keeps both handlers' pad edges visible.
    write TIM6+44, 999
    write TIM6+36, 500
    write TIM6+12, 1
    write SYST+4, 999
    write SYST+8, 0
    write SYST, 7
    write TIM6, 1
    idle
.thumb_func
tim6_irq:
    write TIM6+16, 0
    write GPIOA+24, 32
    bx lr
.thumb_func
systick:
    write GPIOA+24, 0x200000
    bx lr

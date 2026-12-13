#include <spare_irq.h>
#ifndef HIGH_IRQ
#define HIGH_IRQ 84
#endif
.syntax unified
.cpu cortex-m4
.fpu fpv4-sp-d16
.thumb
.section .vectors,"a"
.align 9
.word __stack_top, Reset_Handler, NMI_Handler, HardFault_Handler
.word MemManage_Handler, BusFault_Handler, UsageFault_Handler, 0, 0, 0, 0
.word vPortSVCHandler, 0, 0, xPortPendSVHandler, xPortSysTickHandler
.rept 38
.word 0
.endr
.word USART2_IRQHandler
.set irq, 39
.rept 47
.if irq == LOW_IRQ
.word LOW_HANDLER
.elseif irq == HIGH_IRQ
.word SPI4_IRQHandler
.else
.word 0
.endif
.set irq, irq + 1
.endr
.section .text.Reset_Handler,"ax"
.thumb_func
.global Reset_Handler
Reset_Handler:
  ldr r0, =0xe000ed08
  ldr r1, =__vectors_start
  str r1, [r0]
  ldr r0, =0xe000ed88
  ldr r1, =0x00f00000
  str r1, [r0]
  dsb
  isb
  ldr r0, =__data_load
  ldr r1, =__data_start
  ldr r2, =__data_end
1: cmp r1, r2
  bhs 2f
  ldr r3, [r0], #4
  str r3, [r1], #4
  b 1b
2: ldr r0, =__bss_start
  ldr r1, =__bss_end
  movs r2, #0
3: cmp r0, r1
  bhs 4f
  str r2, [r0], #4
  b 3b
4: bl main
5: b 5b
.thumb_func
.global NMI_Handler
NMI_Handler: b NMI_Handler

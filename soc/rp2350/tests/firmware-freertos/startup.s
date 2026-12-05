/* RP2350 vector table and reset entry. */
.syntax unified
.cpu cortex-m33
.thumb
.section .vectors,"a"
/* 16 core exceptions + 52 IRQs require 512-byte VTOR alignment (ARMv8-M). */
.align 9
.word __stack_top
.word Reset_Handler
.word NMI_Handler
.word HardFault_Handler
.word MemManage_Handler, BusFault_Handler, UsageFault_Handler, HardFault_Handler
.word 0,0,0
.word SVC_Handler
.word 0,0
.word PendSV_Handler
.word SysTick_Handler
.word TIMER0_IRQ_0_Handler
.rept 45
.word 0
.endr
.word SPARE_IRQ_0_Handler
.word SPARE_IRQ_1_Handler
.word SPARE_IRQ_2_Handler
.word SPARE_IRQ_3_Handler
.word 0,0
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
  ldr r0, =__bss_start
  ldr r1, =__bss_end
  movs r2, #0
1: cmp r0, r1
  bhs 2f
  str r2, [r0], #4
  b 1b
2: bl main
3: b 3b
.thumb_func
.global NMI_Handler
NMI_Handler: b NMI_Handler

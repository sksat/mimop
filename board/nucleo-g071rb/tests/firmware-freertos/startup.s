.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors,"a"
.align 8
.word __stack_top, Reset_Handler, NMI_Handler, HardFault_Handler
.word 0, 0, 0, 0, 0, 0, 0
.word vPortSVCHandler, 0, 0, xPortPendSVHandler, xPortSysTickHandler
.rept 32
.word 0
.endr
.section .text.Reset_Handler,"ax"
.thumb_func
.global Reset_Handler
Reset_Handler:
  ldr r0, =__data_load
  ldr r1, =__data_start
  ldr r2, =__data_end
1: cmp r1, r2
  bhs 2f
  ldr r3, [r0]
  str r3, [r1]
  adds r0, #4
  adds r1, #4
  b 1b
2: ldr r0, =__bss_start
  ldr r1, =__bss_end
  movs r2, #0
3: cmp r0, r1
  bhs 4f
  str r2, [r0]
  adds r0, #4
  b 3b
4: bl main
5: b 5b
.thumb_func
.global NMI_Handler
NMI_Handler: b NMI_Handler

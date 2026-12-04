.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors,"a"
.align 7
.word 0x20040000
.word Reset_Handler + 1
.word NMI_Handler + 1
.word HardFault_Handler + 1
.word 0,0,0,0,0,0,0
.word SVC_Handler + 1
.word 0,0
.word PendSV_Handler + 1
.word SysTick_Handler + 1
.section .text.Reset_Handler,"ax"
.thumb_func
.global Reset_Handler
Reset_Handler:
  ldr r0, =0xe000ed08
  ldr r1, =0x20000000
  str r1, [r0]
  ldr r0, =__data_load
  ldr r1, =__data_start
  ldr r2, =__data_end
1: cmp r1, r2
  bcs 2f
  ldr r3, [r0]
  str r3, [r1]
  adds r0, #4
  adds r1, #4
  b 1b
2: ldr r1, =__bss_start
  ldr r2, =__bss_end
  movs r3, #0
3: cmp r1, r2
  bcs 4f
  str r3, [r1]
  adds r1, #4
  b 3b
4: bl main
5: b 5b
.thumb_func
.global NMI_Handler
NMI_Handler: b NMI_Handler

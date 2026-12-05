.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors,"a"
.align 8
.word 0x20040000
.word Reset_Handler + 1
.word NMI_Handler + 1
.word HardFault_Handler + 1
.rept 7
.word 0
.endr
.word 0
.word 0
.word 0
.word 0
.word 0
.rept 32
.word Default_Handler + 1
.endr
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
4: ldr r4, =__init_array_start
  ldr r5, =__init_array_end
6: cmp r4, r5
  bcs 7f
  ldr r0, [r4]
  blx r0
  adds r4, #4
  b 6b
7: bl main
8: b 8b
.thumb_func
.global NMI_Handler
NMI_Handler: b NMI_Handler
.thumb_func
.global Default_Handler
Default_Handler: b Default_Handler

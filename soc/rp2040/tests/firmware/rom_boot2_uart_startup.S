.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "a"
.global rom_boot2_vectors
rom_boot2_vectors:
  .word 0x20041000
  .word rom_boot2_start + 1
  .word 0
  .word 0
.section .text.rom_boot2_start, "ax"
.thumb_func
.global rom_boot2_start
rom_boot2_start:
  bl rom_boot2_uart_main
1: b 1b

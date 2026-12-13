@ Skip the UART banner so WFI starts within the icount warmup.
.equ SYSTICK_ONLY, 1
.include "clock400.s"

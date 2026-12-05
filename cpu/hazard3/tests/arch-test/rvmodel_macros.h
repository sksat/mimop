#ifndef ESSIUN_RVMODEL_MACROS_H
#define ESSIUN_RVMODEL_MACROS_H
#define RVMODEL_DATA_SECTION
#define STANDARD_SM_SUPPORTED
#define RVMODEL_ACCESS_FAULT_ADDRESS 0x90000000
#define RVMODEL_MTIME_ADDRESS 0x0200bff8
#define RVMODEL_MTIMECMP_ADDRESS 0x02004000
#define RVMODEL_MSIP_ADDRESS 0x02000000
#define RVMODEL_INTERRUPT_LATENCY 10
#define RVMODEL_TIMER_INT_SOON_DELAY 5000
#define RVMODEL_SET_MEXT_INT(_R1, _R2) \
  li _R1, 7; li _R2, 0x0c000000; sw _R1, 40(_R2); \
  li _R1, 1024; li _R2, 0x0c002000; sw _R1, 0(_R2); \
  li _R2, 0x0c200000; sw zero, 0(_R2); \
  li _R1, 2; li _R2, 0x10000000; sb _R1, 1(_R2)
#define RVMODEL_CLR_MEXT_INT(_R1, _R2) \
  li _R2, 0x10000001; sb zero, 0(_R2); \
  li _R2, 0x0c200004; lw _R1, 0(_R2); sw _R1, 0(_R2); \
  li _R2, 0x0c002000; sw zero, 0(_R2)

/* Shared storage keeps the data and stack layout identical in both ELFs. */
.pushsection .data
.balign 4
essiun_dump_char:
.word 0
.popsection

#ifdef ESSIUN_ACT_QEMU
/* The signature build uses DUT macros, while retaining ACT's signature
 * layout. Each semihost trap triple is 16-byte aligned for QEMU. */
#undef RVTEST_SAIL_MACROS
/* Tests keep the signature pointer in sp (x2), so the character buffer for
 * SYS_WRITEC lives in its own word outside the signature region. */
.macro ESSIUN_QEMU_DUMP
  la t0, begin_signature
  la t1, end_signature
  la t6, essiun_dump_char
1:
  bgeu t0, t1, 4f
  lw t2, 0(t0)
  li t3, 8
2:
  srli t4, t2, 28
  andi t4, t4, 15
  li t5, 10
  bltu t4, t5, 3f
  addi t4, t4, 87
  j 5f
3:
  addi t4, t4, 48
5:
  sb t4, 0(t6)
  li a0, 3
  mv a1, t6
  .option push
  .option norvc
  .balign 16
  slli x0, x0, 31
  ebreak
  srai x0, x0, 7
  .option pop
  slli t2, t2, 4
  addi t3, t3, -1
  bnez t3, 2b
  li t4, 10
  sb t4, 0(t6)
  li a0, 3
  mv a1, t6
  .option push
  .option norvc
  .balign 16
  slli x0, x0, 31
  ebreak
  srai x0, x0, 7
  .option pop
  addi t0, t0, 4
  j 1b
4:
.endm
.macro ESSIUN_QEMU_EXIT code
  li a1, \code
  li a0, 0x18
  .option push
  .option norvc
  .balign 16
  slli x0, x0, 31
  ebreak
  srai x0, x0, 7
  .option pop
.endm
#define RVMODEL_HALT_PASS ESSIUN_QEMU_DUMP; ESSIUN_QEMU_EXIT 0x20026
#define RVMODEL_HALT_FAIL ESSIUN_QEMU_DUMP; ESSIUN_QEMU_EXIT 0x20023
#define RVMODEL_IO_WRITE_STR(_R1, _R2, _R3, _STR_PTR) \
  li a0, 4; mv a1, _STR_PTR; \
  .option push; .option norvc; .balign 16; \
  slli x0, x0, 31; ebreak; srai x0, x0, 7; .option pop
#else
#define ESSIUN_ACT_EXIT 0x10010000
#define ESSIUN_ACT_UART 0x10000000
#define RVMODEL_HALT_PASS li t0, ESSIUN_ACT_EXIT; sw zero, 0(t0); 1: j 1b
#define RVMODEL_HALT_FAIL li t0, ESSIUN_ACT_EXIT; li t1, 1; sw t1, 0(t0); 1: j 1b
#define RVMODEL_IO_WRITE_STR(_R1, _R2, _R3, _STR_PTR) \
1: lbu _R1, 0(_STR_PTR); beqz _R1, 2f; \
   li _R2, ESSIUN_ACT_UART; sb _R1, 0(_R2); \
   addi _STR_PTR, _STR_PTR, 1; j 1b; 2:
#endif
#endif

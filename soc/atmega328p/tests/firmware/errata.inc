; Common part of the errata_*.S firmware. WORKAROUND is 1 in the build that avoids the erratum.
; errata_e2e.rs reads the reported bytes from REPORT when GPIOR0 is set to their number.

#define REPORT 0x0100
#define GPIOR0 0x1E

.section .text
.global __start
__start:
    clr r1
    ldi r26, lo8(REPORT)
    ldi r27, hi8(REPORT)
    rjmp main

.macro report reg
    st X+, \reg
.endm

.macro finish count
    ldi r16, \count
    out GPIOR0, r16
1:  rjmp 1b
.endm

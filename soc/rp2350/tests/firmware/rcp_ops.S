@ RP2350 redundancy coprocessor (RCP, CP7) exercise — Phase R-4 coproc Step 2.
@
@ Runs the pico-sdk crt0 RCP bring-up (enable CPACR.CP7, `rcp_canary_status`
@ into APSR_nzcv, skip salting if already valid, salt both cores from core 0)
@ and then every non-faulting RCP assertion with valid operands. The
@ assertions use the assembler macros of `hardware/rcp.h` from the pinned
@ third_party/pico-sdk; the bring-up instructions and the reads rcp.h has
@ no assembler macro for are written out. Delay (`mcr`) and no-delay
@ (`mcr2`) forms are mixed so the E2E test can pin the PRNG step count.
@
@ Results on exit: r3 = canary status, r4 = canary(0x42), r5 = canary(0xff),
@ r12 = rcp_random_byte, r0 = 0x600D600D (done sentinel).
@ Delayed instructions completed after the core 0 salt write, before
@ rcp_random_byte: 16 (see tests/rcp_e2e.rs).

#include "hardware/platform_defs.h"
#include "hardware/rcp.h"

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
.global rcp_vectors
rcp_vectors:
    .word 0x20080000                @ initial SP (top of 520KB SRAM)
    .word reset_handler + 1         @ reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r0, =0xE000ED88            @ CPACR
    mov.w r1, #0xC000               @ CP7 = 0b11 (full access)
    str  r1, [r0]
    @ crt0.S uses this status read; rcp.h has no assembler status macro.
    mrc  p7, #1, apsr_nzcv, c0, c0, #0  @ rcp_canary_status → N,C if valid
    bmi  1f
    ldr  r0, =0x89abcdef
    ldr  r1, =0x01234567
    @ crt0.S uses salt writes directly; rcp.h has no assembler salt macro.
    mcrr p7, #8, r0, r1, c0         @ rcp_salt_core0
    ldr  r0, =0x76543210
    ldr  r1, =0xfedcba98
    mcrr p7, #8, r0, r1, c1         @ rcp_salt_core1           [delay 1]
    sev
1:
    mrc  p7, #1, r3, c0, c0, #0     @ rcp_canary_status        [delay 2]
    rcp_canary_get r4, 0x42         @ rcp_canary_get(0x42)     [delay 3]
    rcp_canary_check r4, 0x42       @ rcp_canary_check(0x42)   [delay 4]
    rcp_canary_get_nodelay r5, 0xff @ rcp_canary_get_nodelay(0xff)
    rcp_canary_check_nodelay r5, 0xff @ rcp_canary_check_nodelay(0xff)

    ldr  r6, =0xa500a500            @ true
    ldr  r7, =0x00c300c3            @ false
    rcp_bvalid r6                   @ rcp_bvalid(true)         [delay 5]
    rcp_btrue r6                    @ rcp_btrue(true)          [delay 6]
    rcp_bfalse_nodelay r7           @ rcp_bfalse_nodelay(false)
    rcp_b2valid r6, r7              @ rcp_b2valid(true, false) [delay 7]
    rcp_b2and r6, r6                @ rcp_b2and(true, true)    [delay 8]
    rcp_b2or r7, r6                 @ rcp_b2or(false, true)    [delay 9]
    ldr  r8, =0x12345678            @ xor mask
    eor  r9, r6, r8
    rcp_bxorvalid r9, r8            @ rcp_bxorvalid            [delay 10]
    rcp_bxortrue r9, r8             @ rcp_bxortrue             [delay 11]
    eor  r9, r7, r8
    rcp_bxorfalse_nodelay r9, r8    @ rcp_bxorfalse_nodelay
    ldr  r10, =0x96009600
    eor  r11, r8, r10
    rcp_ivalid r8, r11              @ rcp_ivalid               [delay 12]
    rcp_iequal r8, r8               @ rcp_iequal               [delay 13]

    rcp_count_set 0x10              @ rcp_count_set(0x10)      [delay 14]
    rcp_count_check 0x10            @ rcp_count_check(0x10)    [delay 15]
    rcp_count_check_nodelay 0x11    @ rcp_count_check_nodelay(0x11)
    rcp_count_check 0x12            @ rcp_count_check(0x12)    [delay 16]

    @ rcp.h has no assembler random-byte macro.
    mrc2 p7, #2, r12, c0, c0, #0    @ rcp_random_byte (steps once)

    ldr  r0, =0x600D600D
done:
    b    done

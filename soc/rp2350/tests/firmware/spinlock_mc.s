@ Dual-core lock / atomics E2E for the RP2350 Global Exclusive Monitor and
@ the SIO hardware spinlocks (tests/exclusive_e2e.rs).
@
@ core0 launches core1 through the SIO FIFO boot handshake (0, 0, 1, VTOR,
@ SP, ENTRY), then both cores run `run_all` with the same code:
@
@   phase 0  pico-sdk 2.3.1 software spin lock (PICO_USE_SW_SPIN_LOCKS=1,
@            the RP2350 default): hardware/sync/spin_lock.h's
@            SW_SPIN_LOCK_LOCK / SW_SPIN_LOCK_UNLOCK sequence around a widened
@            non-atomic ++sw_counter. The two retry branches are instrumented
@            separately, so the SDK's opaque inline macro cannot be called.
@   phase 1  pico-sdk hardware spin lock (PICO_USE_SW_SPIN_LOCKS=0):
@            spin_lock_unsafe_blocking / spin_unlock_unsafe on SPINLOCK31
@            (one of the locks RP2350-E2 leaves usable) around ++hw_counter.
@   phase 2  C11 atomic_fetch_add style ldrex/adds/strex loop on
@            atomic_counter; failed STREXes are counted per core.
@   phase 3  control: the same widened ++plain_counter with no lock, which
@            must lose updates (proves the phases really overlap).
@
@ A two-core barrier precedes every phase (ldrex/strex arrival counter), so
@ the cores enter each phase together. Each core counts its SW-lock retries
@ (lock seen taken / strexb shot down, separately), and before each HW-lock
@ attempt, samples SPINLOCK_ST (is_spin_locked), so
@ the test can check that the locks were actually fought over.

.syntax unified
.cpu cortex-m33
.thumb

.equ SIO_BASE,      0xD0000000
.equ FIFO_ST,       0x050
.equ FIFO_WR,       0x054
.equ FIFO_RD,       0x058
.equ SPINLOCK_ST,   0x05C
.equ HW_LOCK_NUM,   31
.equ HW_LOCK,       SIO_BASE + 0x100 + 4 * HW_LOCK_NUM
.equ ITERS,         200
.equ CORE0_SP,      0x20040000
.equ CORE1_SP,      0x20030000

.section .vectors, "ax"
.align 2
.global vector_table
vector_table:
    .word CORE0_SP
    .word reset_handler

.section .text

@ ---------------------------------------------------------------- core 0 --
.thumb_func
.global reset_handler
reset_handler:
    bl      launch_core1
    movs    r0, #0
    bl      run_all
    ldr     r0, =core1_done
1:  ldr     r1, [r0]
    cmp     r1, #0
    beq     1b
.global spin_done
.thumb_func
spin_done:
    b       spin_done

@ ---------------------------------------------------------------- core 1 --
.thumb_func
core1_entry:
    movs    r0, #1
    bl      run_all
    ldr     r0, =core1_done
    movs    r1, #1
    str     r1, [r0]
1:  b       1b

@ essiun's own implementation of the boot ROM core 1 launch protocol in the
@ RP2350 datasheet ("Launching code on processor core 1"), standing in for
@ the SDK's multicore_launch_core1_raw. Each word waits for the ROM echo and
@ a mismatch restarts the sequence; a zero word drains core0's RX FIFO and
@ SEVs first. The ROM echoes ENTRY too before launching core1, so the last
@ word also waits for its echo.
.thumb_func
launch_core1:
    push    {r4-r6, lr}
    ldr     r4, =SIO_BASE
    ldr     r5, =launch_cmds
    movs    r6, #0                  @ seq
next_cmd:
    ldr     r0, [r5, r6, lsl #2]    @ cmd
    cbnz    r0, push_cmd
drain:
    ldr     r1, [r4, #FIFO_ST]
    tst     r1, #1                  @ VLD
    beq     drained
    ldr     r1, [r4, #FIFO_RD]
    b       drain
drained:
    sev
push_cmd:
    ldr     r1, [r4, #FIFO_ST]
    tst     r1, #2                  @ RDY
    beq     push_cmd
    str     r0, [r4, #FIFO_WR]
    sev
wait_echo:
    ldr     r1, [r4, #FIFO_ST]
    tst     r1, #1
    beq     wait_echo
    ldr     r1, [r4, #FIFO_RD]
    adds    r6, #1
    cmp     r1, r0
    it      ne
    movne   r6, #0                  @ mismatch: restart the sequence
    cmp     r6, #6
    bne     next_cmd                @ seq < 6: next word (ENTRY echo ends it)
    pop     {r4-r6, pc}

@ run_all(r0 = core id)
.thumb_func
run_all:
    push    {r4-r7, lr}
    mov     r7, r0
    movs    r0, #0                  @ start line: both cores enter together
    bl      barrier

    @ ---- phase 0: pico-sdk software spin lock ----
    ldr     r4, =ITERS
    ldr     r5, =sw_lock
    ldr     r6, =sw_counter
p0_iter:
    @ SW_SPIN_LOCK_LOCK(lock) — pico-sdk hardware/sync/spin_lock.h. The
    @ two retry branches go through p0_retry, which only counts the retry
    @ and then re-enters the sequence at 1b.
1:  ldaexb  r1, [r5]
    movs    r0, #1
    cmp     r1, #0
    bne     p0_retry                @ lock seen taken
    strexb  r1, r0, [r5]
    cmp     r1, #0
    bne     p0_strex_failed         @ claim failed (intervening write)
    dmb                             @ __mem_fence_acquire()
    @ critical section: ++sw_counter, widened
    ldr     r2, [r6]
    nop
    nop
    nop
    adds    r2, #1
    str     r2, [r6]
    @ SW_SPIN_LOCK_UNLOCK(lock)
    movs    r0, #0
    stlb    r0, [r5]
    @ Desynchronise the cores: a per-core, per-iteration delay of
    @ ((iteration * (core + 1)) & 7) loop turns, so the two claim sequences
    @ drift against each other and both retry paths (lock seen taken and
    @ strexb shot down) fire on both cores.
    adds    r0, r7, #1
    muls    r0, r4, r0
    ands    r0, r0, #7
2:  subs    r0, #1
    bpl     2b
    subs    r4, #1
    bne     p0_iter
    b       p0_end
p0_strex_failed:
    ldr     r3, =strexb_fail_sw
    ldr     r0, [r3, r7, lsl #2]
    adds    r0, #1
    str     r0, [r3, r7, lsl #2]
    b       1b
p0_retry:
    ldr     r3, =contended_sw
    ldr     r0, [r3, r7, lsl #2]
    adds    r0, #1
    str     r0, [r3, r7, lsl #2]
    b       1b
p0_end:
    movs    r0, #1
    bl      barrier

    @ ---- phase 1: pico-sdk hardware spin lock (SIO SPINLOCK31) ----
    ldr     r4, =ITERS
    ldr     r5, =HW_LOCK
    ldr     r6, =hw_counter
p1_iter:
    ldr     r0, =SIO_BASE
    ldr     r0, [r0, #SPINLOCK_ST]  @ is_spin_locked(lock)
    tst     r0, #(1 << HW_LOCK_NUM)
    beq     p1_lock
    ldr     r3, =contended_hw
    ldr     r0, [r3, r7, lsl #2]
    adds    r0, #1
    str     r0, [r3, r7, lsl #2]
p1_lock:
    @ spin_lock_unsafe_blocking: while (!*lock) tight_loop_contents();
1:  ldr     r0, [r5]
    cmp     r0, #0
    beq     1b
    dmb                             @ __mem_fence_acquire()
    ldr     r2, [r6]
    nop
    nop
    nop
    adds    r2, #1
    str     r2, [r6]
    @ spin_unlock_unsafe: __mem_fence_release(); *lock = 0;
    dmb
    movs    r0, #0
    str     r0, [r5]
    subs    r4, #1
    bne     p1_iter
    movs    r0, #2
    bl      barrier

    @ ---- phase 2: atomic_fetch_add via ldrex/strex ----
    ldr     r4, =ITERS
    ldr     r6, =atomic_counter
p2_iter:
1:  ldrex   r2, [r6]
    adds    r2, #1
    strex   r0, r2, [r6]
    cbz     r0, p2_done
    ldr     r3, =strex_fail
    ldr     r0, [r3, r7, lsl #2]
    adds    r0, #1
    str     r0, [r3, r7, lsl #2]
    b       1b
p2_done:
    @ Same per-core drift as phase 0 so the LDREX/STREX windows keep
    @ overlapping in different alignments (not just on the first pass).
    adds    r0, r7, #1
    muls    r0, r4, r0
    ands    r0, r0, #7
2:  subs    r0, #1
    bpl     2b
    subs    r4, #1
    bne     p2_iter
    movs    r0, #3
    bl      barrier

    @ ---- phase 3: control, no lock ----
    ldr     r4, =ITERS
    ldr     r6, =plain_counter
p3_iter:
    ldr     r2, [r6]
    nop
    nop
    nop
    adds    r2, #1
    str     r2, [r6]
    subs    r4, #1
    bne     p3_iter

    pop     {r4-r7, pc}

@ barrier(r0 = index): atomically ++arrive[index], then wait for both cores.
.thumb_func
barrier:
    ldr     r1, =arrive
    add     r1, r1, r0, lsl #4      @ one reservation granule per slot
1:  ldrex   r2, [r1]
    adds    r2, #1
    strex   r3, r2, [r1]
    cmp     r3, #0
    bne     1b
2:  ldr     r2, [r1]
    cmp     r2, #2
    bne     2b
    bx      lr

.ltorg

.section .data
.align 2
launch_cmds:
    .word 0, 0, 1, vector_table, CORE1_SP, core1_entry

@ Each shared variable sits in its own 16-byte reservation granule.
.align 4
.global sw_lock
sw_lock:        .byte 0
.align 4
.global sw_counter
sw_counter:     .word 0
.align 4
.global hw_counter
hw_counter:     .word 0
.align 4
.global atomic_counter
atomic_counter: .word 0
.align 4
.global plain_counter
plain_counter:  .word 0
.align 4
.global contended_sw
contended_sw:   .word 0, 0
.align 4
.global strexb_fail_sw
strexb_fail_sw: .word 0, 0
.align 4
.global contended_hw
contended_hw:   .word 0, 0
.align 4
.global strex_fail
strex_fail:     .word 0, 0
.align 4
arrive:         .space 16 * 4
.align 4
core1_done:     .word 0

/*
 * Portions (marked "pico-sdk ... (verbatim)"):
 * Copyright (c) 2020 Raspberry Pi (Trading) Ltd.
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *
 * 1. Redistributions of source code must retain the above copyright notice,
 *    this list of conditions and the following disclaimer.
 *
 * 2. Redistributions in binary form must reproduce the above copyright
 *    notice, this list of conditions and the following disclaimer in the
 *    documentation and/or other materials provided with the distribution.
 *
 * 3. Neither the name of the copyright holder nor the names of its
 *    contributors may be used to endorse or promote products derived from
 *    this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// Core 1 launch through pico-sdk's multicore_launch_core1_raw.
//
// The launch routine and the FIFO helpers it uses are copied verbatim from
// pico-sdk 2.3.0 (src/rp2_common/pico_multicore/multicore.c and
// include/pico/multicore.h), under the pico-sdk license below.
// Only the minimal SDK environment around them (sio_hw, NVIC enable,
// __sev/__wfe) is re-created below. This single copy is built for RP2040
// (Cortex-M0+, tests in soc/rp2040) and RP2350 (Cortex-M33, tests in
// soc/rp2350): each SoC's tests/firmware/sdk_mc_launch.c is a one-line
// #include of this file, next to its own sdk_mc_launch_startup.s.
//
// The SDK advances only when the boot ROM's reply equals the pushed word,
// ENTRY included, and restarts from the first 0 on a mismatch; a stale
// non-zero word pushed before the launch exercises that restart path.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// --- minimal SDK environment ------------------------------------------------

typedef unsigned int uint;
#define count_of(a) (sizeof(a) / sizeof((a)[0]))

typedef struct {
    uint32_t cpuid;          // 0x000
    uint32_t _pad0[19];      // 0x004..0x04C
    volatile uint32_t fifo_st; // 0x050
    volatile uint32_t fifo_wr; // 0x054
    volatile uint32_t fifo_rd; // 0x058
} sio_hw_t;
#define sio_hw ((sio_hw_t *)0xD0000000u)
#define SIO_FIFO_ST_VLD_BITS 0x1u
#define SIO_FIFO_ST_RDY_BITS 0x2u

#if defined(__ARM_ARCH_8M_MAIN__)
#define SIO_FIFO_IRQ_NUM(core) 25u /* RP2350 SIO_IRQ_FIFO */
#else
#define SIO_FIFO_IRQ_NUM(core) (15u + (core)) /* RP2040 SIO_IRQ_PROC0 + core */
#endif

#define NVIC_ISER ((volatile uint32_t *)0xE000E100u)
#define NVIC_ICER ((volatile uint32_t *)0xE000E180u)
#define NVIC_ICPR ((volatile uint32_t *)0xE000E280u)

static inline void __sev(void) { __asm volatile("sev"); }
static inline void __wfe(void) { __asm volatile("wfe"); }
static inline void tight_loop_contents(void) {}

static bool irq_is_enabled(uint num) {
    return 0 != (NVIC_ISER[num / 32] & (1u << (num % 32)));
}

static void irq_set_enabled(uint num, bool enabled) {
    uint32_t mask = 1u << (num % 32);
    if (enabled) {
        NVIC_ICPR[num / 32] = mask;
        NVIC_ISER[num / 32] = mask;
    } else {
        NVIC_ICER[num / 32] = mask;
    }
}

// --- pico-sdk include/pico/multicore.h (verbatim) ---------------------------

static inline bool multicore_fifo_rvalid(void) {
    return sio_hw->fifo_st & SIO_FIFO_ST_VLD_BITS;
}

static inline bool multicore_fifo_wready(void) {
    return sio_hw->fifo_st & SIO_FIFO_ST_RDY_BITS;
}

static inline void multicore_fifo_push_blocking_inline(uint32_t data) {
    // We wait for the fifo to have some space
    while (!multicore_fifo_wready())
        tight_loop_contents();

    sio_hw->fifo_wr = data;

    // Fire off an event to the other core
    __sev();
}

static inline uint32_t multicore_fifo_pop_blocking_inline(void) {
    // If nothing there yet, we wait for an event first,
    // to try and avoid too much busy waiting
    while (!multicore_fifo_rvalid())
        __wfe();

    return sio_hw->fifo_rd;
}

static inline void multicore_fifo_drain(void) {
    while (multicore_fifo_rvalid())
        (void) sio_hw->fifo_rd;
}

// --- pico-sdk multicore.c (verbatim) ----------------------------------------

void multicore_fifo_push_blocking(uint32_t data) {
    multicore_fifo_push_blocking_inline(data);
}

uint32_t multicore_fifo_pop_blocking(void) {
    return multicore_fifo_pop_blocking_inline();
}

void multicore_launch_core1_raw(void (*entry)(void), uint32_t *sp, uint32_t vector_table) {
    // Allow for the fact that the caller may have already enabled the FIFO IRQ for their
    // own purposes (expecting FIFO content after core 1 is launched). We must disable
    // the IRQ during the handshake, then restore afterward.
    uint irq_num = SIO_FIFO_IRQ_NUM(0);
    bool enabled = irq_is_enabled(irq_num);
    irq_set_enabled(irq_num, false);

    // Values to be sent in order over the FIFO from core 0 to core 1
    //
    // vector_table is value for VTOR register
    // sp is initial stack pointer (SP)
    // entry is the initial program counter (PC) (don't forget to set the thumb bit!)
    const uint32_t cmd_sequence[] =
            {0, 0, 1, (uintptr_t) vector_table, (uintptr_t) sp, (uintptr_t) entry};

#if PICO_MULTICORE_LOCKOUT_BEFORE_CORE1_STARTED
    core_status[1] = CORE_STATUS_LOCKOUT_DISABLED; // we'll assume up front
#endif
    uint seq = 0;
    do {
        uint cmd = cmd_sequence[seq];
        // Always drain the READ FIFO (from core 1) before sending a 0
        if (!cmd) {
            multicore_fifo_drain();
            // Execute a SEV as core 1 may be waiting for FIFO space via WFE
            __sev();
        }
        multicore_fifo_push_blocking(cmd);
        uint32_t response = multicore_fifo_pop_blocking();
        // Move to next state on correct response (echo-d value) otherwise start over
        seq = cmd == response ? seq + 1 : 0;
    } while (seq < count_of(cmd_sequence));

    irq_set_enabled(irq_num, enabled);
}

// --- test program -------------------------------------------------------------

// Shared words (fixed SRAM addresses; the test reads them back).
#define MARK ((volatile uint32_t *)0x20010000u)
// MARK[0] = 0xC0C0 once core 0 returned from the launch
// MARK[1] = 0xC1C1 once core 1 runs
// MARK[2] = MARK[0] + 1, written by core 1 after it saw core 0's marker
// MARK[3] = core 0's FIFO_ST after the launch (RDY only: echoes all consumed)
// MARK[4] = core 1's stack pointer on entry
#define CORE1_STACK_TOP 0x20030000u
#define VECTOR_TABLE 0x20000000u

static void core1_entry(void) {
    uint32_t sp;
    __asm volatile("mov %0, sp" : "=r"(sp));
    MARK[4] = sp;
    MARK[1] = 0xC1C1;
    while (MARK[0] != 0xC0C0)
        ;
    MARK[2] = MARK[0] + 1;
    for (;;)
        ;
}

uint32_t sdk_mc_main(void) {
    // A stale word from an earlier, abandoned attempt: the boot ROM answers
    // with 0, which the SDK's drain-before-0 discards.
    sio_hw->fifo_wr = 0x0BADu;

    multicore_launch_core1_raw(core1_entry, (uint32_t *)CORE1_STACK_TOP, VECTOR_TABLE);

    MARK[3] = sio_hw->fifo_st;
    MARK[0] = 0xC0C0;
    while (MARK[2] != 0xC0C1)
        ;
    return 0x600D;
}

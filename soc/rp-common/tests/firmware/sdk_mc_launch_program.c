// Core 1 launch through the pinned pico-sdk's multicore_launch_core1_raw
// (third_party/pico-sdk, linked from source by the test harness).
//
// The SDK advances only when the boot ROM's reply equals the pushed word,
// ENTRY included, and restarts from the first 0 on a mismatch; a stale
// non-zero word pushed before the launch exercises that restart path.

#include "pico/multicore.h"
#include "hardware/structs/sio.h"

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

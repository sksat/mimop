// essiun-written (MPL-2.0) stand-in for the pico-sdk multicore subset the
// FreeRTOS RP2040 SMP port calls. The core 1 launch follows the boot ROM's
// FIFO protocol as documented in the RP2040 datasheet, section 2.8.2.
#include "pico/multicore.h"
#include "FreeRTOS.h"
#define PSM_FRCE_OFF (*(volatile uint32_t *)0x40010004u)
#define PSM_FRCE_OFF_SET (*(volatile uint32_t *)0x40012004u)
#define PSM_FRCE_OFF_CLR (*(volatile uint32_t *)0x40013004u)
#define PROC1 (1u << 16)
#define SIO_FIFO_IRQ_NUM(core) (SIO_IRQ_PROC0 + (core))

static void multicore_fifo_push_blocking(uint32_t x) {
    while (!(sio_hw->fifo_st & 2u)) tight_loop_contents();
    sio_hw->fifo_wr = x;
    __sev();
}
static uint32_t multicore_fifo_pop_blocking(void) {
    while (!(sio_hw->fifo_st & 1u)) __wfe();
    return sio_hw->fifo_rd;
}

void multicore_reset_core1(void) {
    PSM_FRCE_OFF_SET = PROC1;
    /* Read back FRCE_OFF to fence the APB store and confirm reset. */
    while (!(PSM_FRCE_OFF & PROC1)) tight_loop_contents();
    bool enabled = irq_is_enabled(SIO_IRQ_PROC0);
    irq_set_enabled(SIO_IRQ_PROC0, false);
    PSM_FRCE_OFF_CLR = PROC1;
    uint32_t value = multicore_fifo_pop_blocking();
    configASSERT(value == 0);
    (void)value;
    irq_set_enabled(SIO_IRQ_PROC0, enabled);
}

void multicore_launch_core1_raw(void (*entry)(void), uint32_t *sp, uint32_t vector_table) {
    // The ROM echoes each word; any mismatch restarts the sequence, and every
    // 0 is preceded by draining stale replies (datasheet 2.8.2). The FIFO
    // IRQ is masked so the caller's handler cannot steal the echoes.
    const uint32_t words[] = {0, 0, 1, vector_table, (uint32_t)sp, (uint32_t)entry};
    const uint32_t count = sizeof(words) / sizeof(words[0]);
    const uint irq = SIO_FIFO_IRQ_NUM(0);
    const bool irq_was_enabled = irq_is_enabled(irq);
    irq_set_enabled(irq, false);
    for (uint32_t i = 0; i < count;) {
        if (words[i] == 0) {
            multicore_fifo_drain();
            __sev();
        }
        multicore_fifo_push_blocking(words[i]);
        i = multicore_fifo_pop_blocking() == words[i] ? i + 1 : 0;
    }
    irq_set_enabled(irq, irq_was_enabled);
}

static uint32_t core1_stack[512];
void multicore_launch_core1(void (*entry)(void)) {
    multicore_launch_core1_raw(entry, core1_stack + count_of(core1_stack),
                               *(volatile uint32_t *)0xe000ed08u);
}

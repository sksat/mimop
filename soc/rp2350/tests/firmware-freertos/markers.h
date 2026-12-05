/* RP2350 test observables; FreeRTOS kernel and port use the pinned submodule. */
#ifndef TEST_MARKERS_H
#define TEST_MARKERS_H
#include <stdint.h>
struct markers {
    volatile uint32_t fail, done, idle, milestone_count;
    volatile uint32_t milestones[8];
    volatile uint32_t irq_count, irq_masked_violation, fp_bad, fp_iters[2];
    volatile uint32_t high_count, low_count, high_basepri;
    volatile uint32_t log_count, log[8];
    volatile uint32_t tick_count, tick_edges[32];
};
extern struct markers test_markers;
#define DONE_VALUE 0x444f4e45u
#endif

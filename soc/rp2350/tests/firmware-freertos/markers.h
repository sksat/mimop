/* Fixed SRAM observables for the host harness. */
#ifndef TEST_MARKERS_H
#define TEST_MARKERS_H
#include <stdint.h>
struct markers {
    volatile uint32_t fail, done, idle, milestone_count;
    volatile uint32_t milestones[8];
    volatile uint32_t irq_count, irq_masked_violation, fp_bad, fp_iters[2];
    volatile uint32_t high_count, low_count, high_basepri, ceiling_count;
    volatile uint32_t stkof_armed, stkof1_cfsr, stkof1_psplim;
    volatile uint32_t stkof2_cfsr, stkof2_psp, stkof2_psplim;
    volatile uint32_t stkof_done, spare3_count, stkof_tcb, stkof2_irq_at_fault;
    volatile uint32_t log_count, log[8];
    volatile float tick_fp;
    volatile uint32_t tick_count, tick_edges[32];
};
extern struct markers test_markers;
#define DONE_VALUE 0x444f4e45u
#endif

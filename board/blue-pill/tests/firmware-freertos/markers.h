#ifndef TEST_MARKERS_H
#define TEST_MARKERS_H
#include <stdint.h>
struct markers {
    volatile uint32_t fail, done, idle, tick, ready, counter, queue_sum;
    volatile uint32_t timer_count, notify_count, rx_count, reg_bad, reg_iters[2];
    volatile uint32_t high_count, low_count, high_basepri, log_count, log[4];
    volatile uint32_t blink_count;
};
extern struct markers test_markers;
#define DONE_VALUE 0x444f4e45u
#endif

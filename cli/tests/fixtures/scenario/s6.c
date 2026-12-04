#include "pico.h"
void reset_handler(void) {
    GPIO_OE_SET = 1u << 4;
    uint32_t previous = 0, rise_at = 0, pending = 0;
    for (;;) {
        uint32_t high = GPIO_IN & (1u << 3);
        if (high && !previous) { rise_at = TIMERAWL; pending = 1; }
        if (!high) { GPIO_OUT_CLR = 1u << 4; pending = 0; }
        if (pending && (uint32_t)(TIMERAWL - rise_at) >= 1000) {
            GPIO_OUT_SET = 1u << 4;
            pending = 0;
        }
        previous = high;
    }
}

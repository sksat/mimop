#include "pico.h"
void reset_handler(void) {
    GPIO_OE_SET = 1u << 25;
    uint32_t candidate = 0, stable = 0, since = TIMERAWL;
    for (;;) {
        uint32_t level = (GPIO_IN >> 3) & 1u;
        if (level != candidate) { candidate = level; since = TIMERAWL; }
        if (candidate != stable && (uint32_t)(TIMERAWL - since) >= 10000) {
            stable = candidate;
            if (stable) GPIO_OUT_XOR = 1u << 25;
        }
    }
}

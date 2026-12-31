#include "pico.h"
#define PSM_WDSEL REG(0x40010008)
#define WATCHDOG_CTRL REG(0x40058000)
#define WATCHDOG_LOAD REG(0x40058004)
#define WATCHDOG_REASON REG(0x40058008)
static void watchdog_feed(void) { WATCHDOG_LOAD = 0x7fffff; }
static void watchdog_start(void) {
    // As pico-sdk does: a watchdog reset restarts everything but the oscillators.
    PSM_WDSEL = 0x1fffc;
    watchdog_feed();
    WATCHDOG_CTRL = 1u << 30;
}
void reset_handler(void) {
    uart_init();
    if (WATCHDOG_REASON) uart_puts("recovered from a watchdog reset\n");
    gpio_output(25);
    watchdog_start();
    uart_puts("ready\n");
    for (;;) {
        watchdog_feed();
        if (GPIO_IN & (1u << 2)) GPIO_OUT_SET = 1u << 25;
        else GPIO_OUT_CLR = 1u << 25;
    }
}

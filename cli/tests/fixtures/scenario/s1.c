#include "pico.h"
void reset_handler(void) {
    uart_init();
    uart_puts("ready\n");
    GPIO_OE_SET = 1u << 25;
    while (!(GPIO_IN & (1u << 2))) {}
    GPIO_OUT_SET = 1u << 25;
    uart_puts("pressed\n");
    for (;;) {}
}

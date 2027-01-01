// A push button connects GP2 to GND. The pad pulls the pin up, so a press reads as 0.
#include "pico.h"

#define BUTTON 2
#define LED 25
#define PAD_GPIO(pin) REG(0x4001C004 + 4 * (pin))
#define PAD_PULL_UP (1u << 3)
#define PAD_INPUT_ENABLE (1u << 6)

void reset_handler(void) {
    uart_init();
    gpio_output(LED);
    PAD_GPIO(BUTTON) = PAD_INPUT_ENABLE | PAD_PULL_UP;
    uart_puts("ready\n");
    unsigned was_pressed = 0;
    for (;;) {
        unsigned pressed = !(GPIO_IN & (1u << BUTTON));
        if (pressed == was_pressed) continue;
        was_pressed = pressed;
        if (pressed) {
            GPIO_OUT_SET = 1u << LED;
            uart_puts("pressed\n");
        } else {
            GPIO_OUT_CLR = 1u << LED;
            uart_puts("released\n");
        }
    }
}

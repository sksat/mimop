// Prints each line, toggles the LED and answers with "pong 001", "pong 002" and so on.
#include "link.h"

#define LED 25

static char message[] = "pong 000\n";
static char line[32];

void reset_handler(void) {
    unsigned length = 0;
    uart_init();
    link_init();
    gpio_output(LED);
    for (;;) {
        if (!link_poll(line, sizeof line, &length)) continue;
        uart_puts(line);
        GPIO_OUT_XOR = 1u << LED;
        count_up(message + 5, 3);
        link_puts(message);
    }
}

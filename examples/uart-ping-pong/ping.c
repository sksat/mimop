// Sends "ping 001", "ping 002" and so on. Prints each answer and toggles the LED.
#include "link.h"

#define LED 25
#define PERIOD_US 500000

static char message[] = "ping 000\n";
static char line[32];

void reset_handler(void) {
    unsigned length = 0;
    unsigned last = TIMERAWL - PERIOD_US;
    uart_init();
    link_init();
    gpio_output(LED);
    for (;;) {
        if (link_poll(line, sizeof line, &length)) {
            uart_puts(line);
            GPIO_OUT_XOR = 1u << LED;
        }
        if (TIMERAWL - last >= PERIOD_US) {
            last += PERIOD_US;
            count_up(message + 5, 3);
            link_puts(message);
        }
    }
}

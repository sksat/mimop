// Sends "ping 001", "ping 002" and so on, and prints the answers.
#include "link.h"

static char message[] = "ping 000\n";
static char line[32];

void reset_handler(void) {
    unsigned length = 0;
    unsigned last = TIMERAWL;
    uart_init();
    link_init();
    for (;;) {
        if (link_poll(line, sizeof line, &length)) uart_puts(line);
        if (TIMERAWL - last >= 10000) {
            last += 10000;
            count_up(message + 5, 3);
            link_puts(message);
        }
    }
}

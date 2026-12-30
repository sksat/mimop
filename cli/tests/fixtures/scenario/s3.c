#include "pico.h"
#define ADC_CS REG(0x4004C000)
#define ADC_RESULT REG(0x4004C004)
void reset_handler(void) {
    uart_init();
    ADC_CS = 1u;
    uart_puts("ready\n");
    const char *command = "READ\n";
    unsigned pos = 0;
    for (;;) {
        if (UART_FR & (1u << 4)) continue;
        char c = (char)UART_DR;
        pos = c == command[pos] ? pos + 1 : 0;
        if (pos == 5) {
            pos = 0;
            ADC_CS = 1u | (1u << 2);
            while (!(ADC_CS & (1u << 8))) {}
            // The model maps mV to floor(mV * 4095 / 3300).
            uart_puts(ADC_RESULT >= 1800 ? "TEMP OK\n" : "TEMP LOW\n");
        }
    }
}

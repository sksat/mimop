#include "hardware/structs/uart.h"

void rom_boot2_uart_main(void) {
    uart0_hw->ibrd = 67;
    uart0_hw->fbrd = 52;
    uart0_hw->lcr_h = 0x70;
    uart0_hw->cr = 0x301;
    const char *message = "Hello, world!\r\n";
    while (*message) {
        while (uart0_hw->fr & (1u << 5)) {}
        uart0_hw->dr = (unsigned char)*message++;
    }
    for (;;) {}
}

#include <stdint.h>
#define REG(a) (*(volatile uint32_t *)(a))
#define UART 0x40034000u
void uart_init(void) {
    REG(0x4000c000u) = 0;
    while ((REG(0x4000c008u) & 0x01ffffffu) != 0x01ffffffu) {}
    REG(UART + 0x24) = 26;
    REG(UART + 0x28) = 3;
    REG(UART + 0x2c) = 0x70;
    REG(UART + 0x30) = 0x301;
}
void uart_putc(char c) {
    while (REG(UART + 0x18) & (1u << 5)) {}
    REG(UART) = (uint8_t)c;
}
void uart_puts(const char *s) { while (*s) uart_putc(*s++); }
void uart_number(uint32_t n) {
    char b[11]; unsigned i = 0;
    do { b[i++] = '0' + n % 10; n /= 10; } while (n);
    while (i) uart_putc(b[--i]);
}

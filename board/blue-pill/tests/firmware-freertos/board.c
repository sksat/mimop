#include <stdint.h>
#define R(a) (*(volatile uint32_t *)(a))
#define GPIOA 0x40010800u
#define GPIOC 0x40011000u
#define RCC 0x40021000u
#define USART1 0x40013800u
void board_init(void) {
    R(RCC + 0x18) |= (1u << 14) | (1u << 4) | (1u << 2);
    R(GPIOC + 4) = 0x44244444u;
    R(GPIOA + 4) = 0x444444a4u;
    /* Reset HSI supplies both HCLK and PCLK2. BRR = round(8 MHz / 115200). */
    R(USART1 + 8) = 69;
    R(USART1 + 0x0c) = (1u << 13) | (1u << 3) | (1u << 2) | (1u << 5);
    R(0xe000e424u) = 0x60u << 8;
    R(0xe000e104u) = 1u << 5;
}
void board_led_toggle(void) { R(GPIOC + 0x0c) ^= 1u << 13; }
void uart_putc(char c) {
    while (!(R(USART1) & (1u << 7))) {}
    R(USART1 + 4) = (uint8_t)c;
}
void uart_puts(const char *s) { while (*s) uart_putc(*s++); }
void uart_number(uint32_t n) {
    char b[11]; unsigned i = 0;
    do { b[i++] = '0' + n % 10; n /= 10; } while (n);
    while (i) uart_putc(b[--i]);
}
uint32_t board_rx_read(void) { return R(USART1 + 4) & 0xffu; }
/* RM0008 Table 63: software-pend SPI1/2 (IRQ35/36) on either side of BASEPRI. */
void board_spare_irqs_enable(void) {
    R(0xe000e420u) = 0x20u << 24;
    R(0xe000e424u) |= 0x70u;
    R(0xe000e104u) = (1u << 3) | (1u << 4);
}
void board_spare_irqs_pend(void) {
    R(0xe000e204u) = (1u << 3) | (1u << 4);
}

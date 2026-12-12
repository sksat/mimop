#include <stdint.h>
#include <spare_irq.h>
#define R(a) (*(volatile uint32_t *)(a))
#define GPIOA 0x40020000u
#define RCC 0x40023800u
#define USART2 0x40004400u
void board_init(void) {
    R(RCC + 0x30) |= 1u;
    R(RCC + 0x40) |= 1u << 17;
    uint32_t moder = R(GPIOA);
    moder &= ~((3u << 4) | (3u << 6) | (3u << 10));
    R(GPIOA) = moder | (2u << 4) | (2u << 6) | (1u << 10);
    R(GPIOA + 0x20) = (R(GPIOA + 0x20) & ~((15u << 8) | (15u << 12))) | (7u << 8) | (7u << 12);
    /* RM0383 USARTDIV = 16 MHz / 115200, rounded to the nearest BRR. */
    R(USART2 + 0x08) = 139;
    R(USART2 + 0x0c) = (1u << 13) | (1u << 3) | (1u << 2) | (1u << 5);
    R(0xe000e424u) = 0x60u << 16;
    R(0xe000e104u) = 1u << 6;
}
void board_led_toggle(void) { R(GPIOA + 0x14) ^= 1u << 5; }
void uart_putc(char c) {
    while (!(R(USART2) & (1u << 7))) {}
    R(USART2 + 4) = (uint8_t)c;
}
void uart_puts(const char *s) { while (*s) uart_putc(*s++); }
void uart_number(uint32_t n) {
    char b[11]; unsigned i = 0;
    do { b[i++] = '0' + n % 10; n /= 10; } while (n);
    while (i) uart_putc(b[--i]);
}
uint32_t board_rx_read(void) { return R(USART2 + 4) & 0xffu; }
#define SPARE_MASK ((1u << (84 - 64)) | (1u << (LOW_IRQ - 64)))
void board_spare_irqs_enable(void) {
#if LOW_IRQ == 85
    R(0xe000e454u) = 0x70u << 8 | 0x20u;
#else
    volatile uint8_t *priority = (volatile uint8_t *)0xe000e400u;
    priority[84] = 0x20;
    priority[LOW_IRQ] = 0x70;
#endif
    R(0xe000e108u) = SPARE_MASK;
}
void board_spare_irqs_pend(void) {
    R(0xe000e208u) = SPARE_MASK;
}

#include <stdint.h>
#define R(a) (*(volatile uint32_t *)(a))
#define GPIOA 0x50000000u
#define RCC 0x40021000u
#define USART2 0x40004400u
void board_init(void) {
    R(RCC + 0x34) |= 1u;
    R(RCC + 0x3c) |= 1u << 17;
    uint32_t moder = R(GPIOA);
    moder &= ~((3u << 4) | (3u << 6) | (3u << 10));
    R(GPIOA) = moder | (2u << 4) | (2u << 6) | (1u << 10);
    R(GPIOA + 0x20) = (R(GPIOA + 0x20) & ~((15u << 8) | (15u << 12))) | (1u << 8) | (1u << 12);
    R(USART2 + 0x0c) = 139;
    R(USART2) = (1u << 0) | (1u << 2) | (1u << 3);
}
void board_led_toggle(void) { R(GPIOA + 0x14) ^= 1u << 5; }
void uart_putc(char c) {
    while (!(R(USART2 + 0x1c) & (1u << 7))) {}
    R(USART2 + 0x28) = (uint8_t)c;
}
void uart_puts(const char *s) { while (*s) uart_putc(*s++); }

#include <stdint.h>

#define R(a) (*(volatile uint32_t *)(a))
#define GPIOD 0x58020c00u
#define RCC 0x58024400u
#define USART3 0x40004800u

void board_init(void) {
    R(RCC + 0xe0) |= 1u << 3;
    R(RCC + 0xe8) |= 1u << 18;
    R(GPIOD + 0x24) = (R(GPIOD + 0x24) & ~15u) | 7u;
    R(GPIOD) = (R(GPIOD) & ~(3u << 16)) | (2u << 16);
    R(USART3 + 0x0c) = (64000000u + 57600u) / 115200u;
    R(USART3) = (1u << 3) | 1u;
}

void uart_putc(char c) {
    while (!(R(USART3 + 0x1c) & (1u << 7))) {}
    R(USART3 + 0x28) = (uint8_t)c;
}

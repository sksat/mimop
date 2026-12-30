#include <stdint.h>
#define REG(addr) (*(volatile uint32_t *)(addr))
#define GPIO_IN REG(0xD0000004)
#define GPIO_OUT_SET REG(0xD0000014)
#define GPIO_OUT_CLR REG(0xD0000018)
#define GPIO_OUT_XOR REG(0xD000001C)
#define GPIO_OE_SET REG(0xD0000024)
#define TIMERAWL REG(0x40054028)
#define UART_DR REG(0x40034000)
#define UART_FR REG(0x40034018)
#define UART_IBRD REG(0x40034024)
#define UART_FBRD REG(0x40034028)
#define UART_LCR_H REG(0x4003402C)
#define UART_CR REG(0x40034030)
#define GPIO_CTRL(pin) REG(0x40014004 + 8 * (pin))
// A pad follows SIO only after FUNCSEL selects it (RP2040 datasheet 2.19.2).
static void gpio_output(unsigned pin) {
    GPIO_OE_SET = 1u << pin;
    GPIO_CTRL(pin) = 5;
}
static void uart_init(void) {
    UART_IBRD = 26;
    UART_FBRD = 3;
    UART_LCR_H = (3u << 5) | (1u << 4);
    UART_CR = 1u | (1u << 8) | (1u << 9);
}
static void uart_puts(const char *s) {
    while (*s) {
        while (UART_FR & (1u << 5)) {}
        UART_DR = (uint8_t)*s++;
    }
}

#include <stdint.h>

#define REG(addr) (*(volatile uint32_t *)(addr))
#define RESETS_RESET REG(0x4000c000)
#define RESETS_DONE REG(0x4000c008)
#define IO_BANK0_GPIO0_CTRL REG(0x40014004)
#define IO_BANK0_GPIO1_CTRL REG(0x4001400c)
#define UART_DR REG(0x40034000)
#define UART_FR REG(0x40034018)
#define UART_IBRD REG(0x40034024)
#define UART_FBRD REG(0x40034028)
#define UART_LCR_H REG(0x4003402c)
#define UART_CR REG(0x40034030)

static void putc(char c) {
    while (UART_FR & (1u << 5)) {}
    UART_DR = (uint8_t)c;
}

static void puts(const char *s) {
    while (*s) putc(*s++);
}

static uint32_t getc(void) {
    while (UART_FR & (1u << 4)) {}
    return UART_DR;
}

static uint8_t crc8(uint8_t crc, uint8_t byte) {
    crc ^= byte;
    for (unsigned i = 0; i < 8; ++i)
        crc = (crc & 0x80) ? (uint8_t)((crc << 1) ^ 7) : (uint8_t)(crc << 1);
    return crc;
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_DONE & 0x01ffffffu) != 0x01ffffffu) {}
    IO_BANK0_GPIO0_CTRL = 2;
    IO_BANK0_GPIO1_CTRL = 2;
    UART_IBRD = 26;
    UART_FBRD = 3;
    UART_LCR_H = (3u << 5) | (1u << 4);
    UART_CR = 1u | (1u << 8) | (1u << 9);
    puts("ready\n");

    for (;;) {
        uint32_t word = getc();
        unsigned len = word & 0xff;
        unsigned line_error = word & 0xf00;
        if (len < 1 || len > 16) {
            puts(line_error ? "NAK line\n" : "NAK len\n");
            continue;
        }
        uint8_t crc = crc8(0, (uint8_t)len);
        for (unsigned i = 0; i < len; ++i) {
            word = getc();
            line_error |= word & 0xf00;
            crc = crc8(crc, (uint8_t)word);
        }
        word = getc();
        line_error |= word & 0xf00;
        if (line_error) puts("NAK line\n");
        else if (crc != (uint8_t)word) puts("NAK crc\n");
        else {
            puts("ACK ");
            putc((char)('0' + len));
            putc('\n');
        }
    }
}

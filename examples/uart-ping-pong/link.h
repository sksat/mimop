// UART1 on GP4 (TX) and GP5 (RX) carries lines of text to the other Pico.
#include "pico.h"

#define LINK_DR REG(0x40038000)
#define LINK_FR REG(0x40038018)

static void link_init(void) {
    REG(0x40038024) = 26;  // 115200 baud
    REG(0x40038028) = 3;
    REG(0x4003802C) = (3u << 5) | (1u << 4);
    REG(0x40038030) = 1u | (1u << 8) | (1u << 9);
    GPIO_CTRL(4) = 2;
    GPIO_CTRL(5) = 2;
}

static void link_puts(const char *s) {
    while (*s) {
        while (LINK_FR & (1u << 5)) {}
        LINK_DR = (uint8_t)*s++;
    }
}

// Takes one character if there is one. Returns 1 at the end of a line.
static int link_poll(char *line, unsigned size, unsigned *length) {
    if (LINK_FR & (1u << 4)) return 0;
    char c = (char)LINK_DR;
    if (*length < size - 1) line[(*length)++] = c;
    line[*length] = 0;
    if (c != '\n') return 0;
    *length = 0;
    return 1;
}

// Adds one to a decimal number in text.
static void count_up(char *text, unsigned digits) {
    while (digits && ++text[--digits] > '9') text[digits] = '0';
}

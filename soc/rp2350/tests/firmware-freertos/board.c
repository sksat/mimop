/* RP2350 clock, UART and TIMER0 support. */
#include <stdint.h>
#define REG(a) (*(volatile uint32_t *)(a))
#define CLR(a) REG((a) + 0x3000u)
#define SET(a) REG((a) + 0x2000u)
#define RESETS 0x40020000u
#define CLOCKS 0x40010000u
#define XOSC 0x40048000u
#define PLL_SYS 0x40050000u
#define TICKS 0x40108000u
#define UART 0x40070000u
#define TIMER0 0x400b0000u
static void unreset(uint32_t bits) {
    CLR(RESETS) = bits;
    while ((REG(RESETS + 8) & bits) != bits) {}
}
void clocks_init(void) {
    /* RP2350 datasheet: FREQ_RANGE 1_15MHZ for the 12 MHz crystal. */
    REG(XOSC + 0x00) = 0xaa0;
    /* STARTUP counts 256-cycle periods, about 1 ms at 12 MHz. */
    REG(XOSC + 0x0c) = 47;
    SET(XOSC + 0x00) = 0xfab000;
    while (!(REG(XOSC + 0x04) & 0x80000000u)) {}
    CLR(CLOCKS + 0x3c) = 1;
    while (REG(CLOCKS + 0x44) != 1) {}
    REG(CLOCKS + 0x30) = 2;
    while (REG(CLOCKS + 0x38) != 4) {}
    unreset(1u << 14);
    REG(PLL_SYS + 0x0) = 1;
    /* 12 MHz reference × FBDIV 125 = 1500 MHz VCO. */
    REG(PLL_SYS + 0x8) = 125;
    CLR(PLL_SYS + 0x4) = 0x21;
    while (!(REG(PLL_SYS + 0x0) & 0x80000000u)) {}
    /* POSTDIV1 5 × POSTDIV2 2 gives 150 MHz. */
    REG(PLL_SYS + 0xc) = (5u << 16) | (2u << 12);
    CLR(PLL_SYS + 0x4) = 0x8;
    /* CLK_SYS AUXSRC selects PLL_SYS before SRC switches to AUX. */
    REG(CLOCKS + 0x3c) = 0;
    REG(CLOCKS + 0x3c) = 1;
    while (REG(CLOCKS + 0x44) != 2) {}
    /* CLK_PERI enable supplies UART0. */
    REG(CLOCKS + 0x48) = 0x800;
    for (uint32_t gen = 0; gen < 6; ++gen) {
        /* TICKS CYCLES=12 derives 1 us from the 12 MHz clk_ref. */
        REG(TICKS + gen * 12 + 4) = 12;
        REG(TICKS + gen * 12) = 1;
    }
}
void uart_init(void) {
    clocks_init();
    unreset(1u << 26);
    /* PL011 IBRD/FBRD 81/24 gives 115200 baud from 150 MHz clk_peri. */
    REG(UART + 0x24) = 81;
    REG(UART + 0x28) = 24;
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
void timer0_ack(void) { REG(TIMER0 + 0x3c) = 1; }
void timer0_alarm_after(uint32_t us) { REG(TIMER0 + 0x10) = REG(TIMER0 + 0x28) + us; }
void timer0_enable_alarm_irq(void) {
    CLR(RESETS) = 1u << 23;
    while (!(REG(RESETS + 8) & (1u << 23))) {}
    /* TIMER0 INTE enables ALARM0; NVIC IPR byte 0 sets IRQ0 priority 0x30. */
    REG(TIMER0 + 0x40) = 1;
    REG(0xe000e400u) = 3u << 4;
    REG(0xe000e100u) = 1;
}

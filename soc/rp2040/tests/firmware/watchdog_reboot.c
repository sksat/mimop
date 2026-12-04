#include <stdint.h>

#define REG(addr) (*(volatile uint32_t *)(addr))
#define RESETS_RESET REG(0x4000c000)
#define UART_DR REG(0x40034000)
#define UART_FR REG(0x40034018)
#define UART_IBRD REG(0x40034024)
#define UART_FBRD REG(0x40034028)
#define UART_LCR_H REG(0x4003402c)
#define UART_CR REG(0x40034030)
#define WD_CTRL REG(0x40058000)
#define WD_LOAD REG(0x40058004)
#define WD_REASON REG(0x40058008)
#define WD_SCRATCH0 REG(0x4005800c)
#define WD_SCRATCH1 REG(0x40058010)
#define WD_SCRATCH4 REG(0x4005801c)
#define WD_SCRATCH5 REG(0x40058020)
#define WD_SCRATCH6 REG(0x40058024)
#define WD_SCRATCH7 REG(0x40058028)
#define PSM_WDSEL REG(0x40010008)

static void uart_init(void) {
    RESETS_RESET = 0;
    UART_IBRD = 26;
    UART_FBRD = 3;
    UART_LCR_H = 3u << 5;
    UART_CR = 1u | (1u << 8) | (1u << 9);
}
static void putc(char c) {
    while (UART_FR & (1u << 5)) {}
    UART_DR = (uint32_t)c;
}
static void puts(const char *s) {
    while (*s) putc(*s++);
}
static void halt(void) {
    for (;;) __asm__ volatile ("b .");
}
__attribute__((noinline)) void scratch_entry(void) {
    uart_init();
    puts("Scratch boot\n");
    halt();
}
void reset_handler(void) {
    uint32_t reason = WD_REASON;
    uint32_t k = WD_SCRATCH0;
    uart_init();
    if (reason != 0) puts("Watchdog caused reboot\n");
    if ((reason & 1u) && WD_SCRATCH4 == 0x6ab73121u) {
        puts("Watchdog enable caused reboot\n");
    }
    if (reason & 1u) {
        puts("Rebooted by Watchdog! n=");
        putc((char)('0' + k));
        putc('\n');
    } else {
        puts("Clean boot\n");
    }
    WD_SCRATCH0 = k + 1;
    if (k == 0) {
        PSM_WDSEL = 0x1fffc;
        WD_SCRATCH4 = 0x6ab73121u;
        WD_LOAD = 2u * 200u;
        WD_CTRL = 1u << 30;
        uint32_t start = REG(0x40054028);
        while (REG(0x40054028) - start < 150u) {}
        WD_SCRATCH1 = REG(0x40054028);
        WD_LOAD = 2u * 200u;
        halt();
    }
    if (k == 1) {
        uint32_t start = REG(0x40054028);
        while (REG(0x40054028) - start < 300u) {}
        uint32_t pc = (uint32_t)(uintptr_t)&scratch_entry;
        WD_SCRATCH4 = 0xb007c0d3;
        WD_SCRATCH5 = pc ^ 0x4ff83f2d;
        WD_SCRATCH6 = 0x20042000;
        WD_SCRATCH7 = pc;
        WD_CTRL = 1u << 31;
    }
    halt();
}

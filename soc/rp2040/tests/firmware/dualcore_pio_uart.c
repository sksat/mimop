// PIO UART TX on core 0 while core 1 sleeps in WFE.
//
// Same PIO program and CPU loop as pio_uart_tx.c (spin on FSTAT.TXFULL,
// then write TXF0), but core 0 first launches core 1 through the boot ROM
// FIFO handshake. Core 1 is an SDK-style worker waiting for a command with
// `multicore_fifo_pop_blocking` (FIFO_ST.VLD check + WFE); no command ever
// arrives, so it sleeps for the whole run while core 0 polls the PIO.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#define TX_PIN            4
#define GPIO_CTRL(n)      (*(volatile uint32_t *)(IO_BANK0_BASE + (n)*8 + 4))

#define PIO0_BASE          0x50200000
#define PIO0_CTRL          (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_FSTAT         (*(volatile uint32_t *)(PIO0_BASE + 0x004))
#define PIO0_TXF0          (*(volatile uint32_t *)(PIO0_BASE + 0x010))
#define PIO0_INSTR_MEM(n)  (*(volatile uint32_t *)(PIO0_BASE + 0x048 + (n)*4))
#define PIO0_SM0_CLKDIV    (*(volatile uint32_t *)(PIO0_BASE + 0x0C8))
#define PIO0_SM0_EXECCTRL  (*(volatile uint32_t *)(PIO0_BASE + 0x0CC))
#define PIO0_SM0_SHIFTCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0D0))
#define PIO0_SM0_INSTR     (*(volatile uint32_t *)(PIO0_BASE + 0x0D8))
#define PIO0_SM0_PINCTRL   (*(volatile uint32_t *)(PIO0_BASE + 0x0DC))

#define FSTAT_TXFULL_SM0   (1u << 16)

#define FIFO_ST (*(volatile uint32_t *)0xd0000050u)
#define FIFO_WR (*(volatile uint32_t *)0xd0000054u)
#define FIFO_RD (*(volatile uint32_t *)0xd0000058u)

static const uint16_t uart_tx_program[4] = {0x9fa0, 0xf727, 0x6001, 0x0642};
volatile uint32_t command;

static void push_blocking(uint32_t value) {
    while (!(FIFO_ST & 2u)) {}
    FIFO_WR = value;
    __asm volatile("sev" ::: "memory");
}

static uint32_t pop_blocking(void) {
    while (!(FIFO_ST & 1u)) __asm volatile("wfe" ::: "memory");
    return FIFO_RD;
}

static void core1_main(void) {
    for (;;) command = pop_blocking();
}

static void pio_uart_putc(char c) {
    while (PIO0_FSTAT & FSTAT_TXFULL_SM0)
        ;
    PIO0_TXF0 = (uint32_t)c;
}

static void pio_uart_puts(const char *s) {
    while (*s) {
        pio_uart_putc(*s++);
    }
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    const uint32_t boot[] = {0, 0, 1, 0x20000000u, 0x20041000u,
                             (uint32_t)core1_main | 1u};
    for (unsigned i = 0; i < 6;) {
        // The ROM sends a ready zero at power-on. Match the SDK launch loop:
        // drain it before each zero command, then wake a ROM FIFO-space wait.
        if (boot[i] == 0) {
            while (FIFO_ST & 1u) (void)FIFO_RD;
            __asm volatile("sev" ::: "memory");
        }
        push_blocking(boot[i]);
        if (pop_blocking() == boot[i]) ++i;
        else i = 0;
    }

    GPIO_CTRL(TX_PIN) = 6; // FUNCSEL = PIO0

    for (int i = 0; i < 4; i++) {
        PIO0_INSTR_MEM(i) = uart_tx_program[i];
    }

    PIO0_SM0_CLKDIV = (135u << 16) | (162u << 8); // 135.63
    PIO0_SM0_EXECCTRL = (1u << 30) | (3u << 12) | (0u << 7);
    PIO0_SM0_SHIFTCTRL = (1u << 19) | (1u << 30);
    PIO0_SM0_PINCTRL = (2u << 29) | (TX_PIN << 10) | (TX_PIN << 5) | (1u << 26) |
                       (1u << 20) | TX_PIN;
    PIO0_SM0_INSTR = 0xE001; // set pins, 1 (line idles high)
    PIO0_SM0_INSTR = 0xE081; // set pindirs, 1

    PIO0_CTRL = 0x01;

    for (;;) {
        pio_uart_puts("Hello from core 0 while core 1 sleeps in WFE!\r\n");
    }
}

// PIO UART TX benchmark firmware for the RP2040 emulator.
//
// The PIO program is pico-examples' uart_tx.pio (8 SM cycles per bit,
// 1 optional side-set pin) at 115200 baud: clkdiv 135.63 at 125 MHz. The
// CPU sends a string forever the way the SDK's uart_tx_program_putc does:
// spin on FSTAT.TXFULL, then write TXF0.
//
//   0: pull           side 1 [7]   ; 0x9fa0
//   1: set x, 7       side 0 [7]   ; 0xf727
//   2: out pins, 1                 ; 0x6001
//   3: jmp x--, 2            [6]   ; 0x0642
//   (wrap 3 -> 0)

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

static const uint16_t uart_tx_program[4] = {0x9fa0, 0xf727, 0x6001, 0x0642};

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

    GPIO_CTRL(TX_PIN) = 6; // FUNCSEL = PIO0

    for (int i = 0; i < 4; i++) {
        PIO0_INSTR_MEM(i) = uart_tx_program[i];
    }

    PIO0_SM0_CLKDIV = (135u << 16) | (162u << 8); // 135.63
    // side_en (optional side-set), wrap 3 -> 0
    PIO0_SM0_EXECCTRL = (1u << 30) | (3u << 12) | (0u << 7);
    // shift right, no autopull, join TX FIFO
    PIO0_SM0_SHIFTCTRL = (1u << 19) | (1u << 30);
    // sideset_count = 2 (1 bit + enable), sideset_base = out_base = set_base
    // = pin, out_count = 1, set_count = 1
    PIO0_SM0_PINCTRL = (2u << 29) | (TX_PIN << 10) | (TX_PIN << 5) | (1u << 26) |
                       (1u << 20) | TX_PIN;
    PIO0_SM0_INSTR = 0xE001; // set pins, 1 (line idles high)
    PIO0_SM0_INSTR = 0xE081; // set pindirs, 1

    PIO0_CTRL = 0x01;

    for (;;) {
        pio_uart_puts("Hello from PIO UART TX on the essiun emulator!\r\n");
    }
}

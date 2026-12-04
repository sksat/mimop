// PIO loopback test for RP2040 emulator.
// PIO program: pull from TX FIFO → OUT pins → IN pins → push to RX FIFO.
// Host writes a value to TX FIFO, reads it back from RX FIFO, prints via UART.
//
// PIO program (3 instructions, wrap 0→2):
//   0: pull block         ; 0x8080 — wait for TX data
//   1: out pins, 32       ; 0x6000 — output 32 bits to pins
//   2: in pins, 32        ; 0x4000 — input 32 bits from pins
//      (autopush sends to RX FIFO)

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000

#define UART0_BASE        0x40034000
#define UART0_DR          (*(volatile uint32_t *)(UART0_BASE + 0x00))
#define UART0_CR          (*(volatile uint32_t *)(UART0_BASE + 0x30))

// PIO0 registers
#define PIO0_BASE         0x50200000
#define PIO0_CTRL         (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_FSTAT        (*(volatile uint32_t *)(PIO0_BASE + 0x004))
#define PIO0_INSTR_MEM(n) (*(volatile uint32_t *)(PIO0_BASE + 0x048 + (n)*4))
#define PIO0_SM0_CLKDIV   (*(volatile uint32_t *)(PIO0_BASE + 0x0C8))
#define PIO0_SM0_EXECCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0CC))
#define PIO0_SM0_SHIFTCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0D0))
#define PIO0_SM0_PINCTRL  (*(volatile uint32_t *)(PIO0_BASE + 0x0DC))
#define PIO0_SM0_INSTR    (*(volatile uint32_t *)(PIO0_BASE + 0x0D8))
#define PIO0_TXF0         (*(volatile uint32_t *)(PIO0_BASE + 0x010))
#define PIO0_RXF0         (*(volatile uint32_t *)(PIO0_BASE + 0x020))

// PIO instructions
#define PIO_PULL_BLOCK     0x80A0  // pull block (bit7=pull, bit5=block)
#define PIO_OUT_PINS_32    0x6000  // out pins, 32
#define PIO_IN_PINS_32     0x4000  // in pins, 32

// SET pindirs, 0x1F (set 5 pins as output) — opcode=111, dst=100(PINDIRS), data=11111
#define PIO_SET_PINDIRS_1F 0xE09F
// SET pindirs, 0x07 (set 3 pins as output) — opcode=111, dst=100(PINDIRS), data=00111
#define PIO_SET_PINDIRS_07 0xE087

// SM0_EXECCTRL: wrap_top=2, wrap_bottom=0
#define EXECCTRL_WRAP_2_0 ((2u << 12) | (0u << 7))

// SM0_SHIFTCTRL: autopush=1, in_shift_right=1, out_shift_right=1, push_thresh=0(=32)
#define SHIFTCTRL_AUTOPUSH ((1u << 16) | (1u << 18) | (1u << 19) | (0u << 20))

static void uart_putc(char c) {
    UART0_DR = (uint32_t)c;
}

static void uart_put_hex8(uint32_t val) {
    static const char hex[] = "0123456789ABCDEF";
    for (int i = 28; i >= 0; i -= 4) {
        uart_putc(hex[(val >> i) & 0xF]);
    }
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Enable UART0 TX
    UART0_CR = (1 << 0) | (1 << 8);

    // Set GPIO0-7 function to PIO0 (function 6) for loopback
    for (int i = 0; i < 8; i++) {
        *(volatile uint32_t *)(IO_BANK0_BASE + i*8 + 4) = 6;
    }

    // Load PIO program
    PIO0_INSTR_MEM(0) = PIO_PULL_BLOCK;
    PIO0_INSTR_MEM(1) = PIO_OUT_PINS_32;
    PIO0_INSTR_MEM(2) = PIO_IN_PINS_32;

    // Configure SM0
    PIO0_SM0_CLKDIV = (1u << 16);      // clkdiv = 1
    PIO0_SM0_EXECCTRL = EXECCTRL_WRAP_2_0;
    PIO0_SM0_SHIFTCTRL = SHIFTCTRL_AUTOPUSH;

    // Set pin directions for GPIO0-4 (set_base=0, set_count=5)
    // PINCTRL: out_count=8, out_base=0, set_base=0, set_count=5, in_base=0
    PIO0_SM0_PINCTRL = (8u << 20) | (0u << 0) | (0u << 5) | (5u << 26) | (0u << 15);
    PIO0_SM0_INSTR = PIO_SET_PINDIRS_1F;  // set pins 0-4 as output

    // Set pin directions for GPIO5-7 (set_base=5, set_count=3)
    PIO0_SM0_PINCTRL = (8u << 20) | (0u << 0) | (5u << 5) | (3u << 26) | (0u << 15);
    PIO0_SM0_INSTR = PIO_SET_PINDIRS_07;  // set pins 5-7 as output

    // Restore PINCTRL for normal operation (out_base=0, out_count=8, set_base=0, set_count=1)
    PIO0_SM0_PINCTRL = (8u << 20) | (0u << 0) | (0u << 5) | (1u << 26) | (0u << 15);

    // Enable SM0
    PIO0_CTRL = 0x01;

    // Write test value to TX FIFO
    PIO0_TXF0 = 0x42;

    // Wait for RX FIFO to have data (FSTAT bit 8 = RXEMPTY for SM0)
    while (PIO0_FSTAT & (1 << 8))
        ;

    // Read from RX FIFO
    uint32_t result = PIO0_RXF0;

    // Print result as hex + newline
    uart_put_hex8(result);
    uart_putc('\r');
    uart_putc('\n');

    while (1)
        ;
}

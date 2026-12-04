// DMA-to-PIO TX test for RP2040 emulator.
// DMA transfers 8 words from memory to PIO0 TX FIFO (DREQ-paced).
// PIO program: pull → OUT pins (8 bits) → push to RX (for observation).
// The test verifies GPIO output changes as DMA feeds data through PIO.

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

// DMA registers
#define DMA_BASE          0x50000000
#define DMA_CH0_READ_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG  (*(volatile uint32_t *)(DMA_BASE + 0x0C))

// PIO instructions
#define PIO_PULL_BLOCK     0x80A0  // pull block (bit7=pull, bit5=block)
#define PIO_OUT_PINS_8     0x6008  // out pins, 8
// SET pindirs, 0x1F (5 pins as output)
#define PIO_SET_PINDIRS_1F 0xE09F
// SET pindirs, 0x07 (3 pins as output)
#define PIO_SET_PINDIRS_07 0xE087

// DREQ for PIO0 TX0 = 0
#define DREQ_PIO0_TX0  0

// DMA CTRL: EN=1 | DATA_SIZE=2(word) | INCR_READ=1 | INCR_WRITE=0 | TREQ_SEL=PIO0_TX0
#define DMA_CTRL_WORD_PIO0TX0 (0x01 | (2u << 2) | (1u << 4) | (0u << 5) | ((uint32_t)DREQ_PIO0_TX0 << 15))

// SM0_PINCTRL: out_base=0, out_count=8, set_base=0, set_count=1
#define PINCTRL_OUT8 ((8u << 20) | (0u << 0) | (0u << 5) | (1u << 26))

// SM0_EXECCTRL: wrap_top=1, wrap_bottom=0
#define EXECCTRL_WRAP_1_0 ((1u << 12) | (0u << 7))

static volatile uint32_t dma_data[8] = {
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80
};

static void uart_putc(char c) {
    UART0_DR = (uint32_t)c;
}

static void uart_put_hex8(uint32_t val) {
    const char hex[] = "0123456789ABCDEF";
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

    // Set GPIO0-7 function to PIO0 (func 6)
    for (int i = 0; i < 8; i++) {
        *(volatile uint32_t *)(IO_BANK0_BASE + i*8 + 4) = 6;
    }

    // Load PIO program: pull → out pins
    PIO0_INSTR_MEM(0) = PIO_PULL_BLOCK;
    PIO0_INSTR_MEM(1) = PIO_OUT_PINS_8;

    // Configure SM0
    PIO0_SM0_CLKDIV = (1u << 16);       // clkdiv = 1
    PIO0_SM0_EXECCTRL = EXECCTRL_WRAP_1_0;

    // Set pin directions for GPIO0-4 (set_base=0, set_count=5)
    PIO0_SM0_PINCTRL = (8u << 20) | (0u << 0) | (0u << 5) | (5u << 26);
    PIO0_SM0_INSTR = PIO_SET_PINDIRS_1F;

    // Set pin directions for GPIO5-7 (set_base=5, set_count=3)
    PIO0_SM0_PINCTRL = (8u << 20) | (0u << 0) | (5u << 5) | (3u << 26);
    PIO0_SM0_INSTR = PIO_SET_PINDIRS_07;

    // Restore PINCTRL for normal operation
    PIO0_SM0_PINCTRL = PINCTRL_OUT8;

    // Enable SM0
    PIO0_CTRL = 0x01;

    // Configure DMA: dma_data → PIO0 TXF0, word-sized, DREQ-paced
    DMA_CH0_READ_ADDR = (uint32_t)dma_data;
    DMA_CH0_WRITE_ADDR = (uint32_t)&PIO0_TXF0;
    DMA_CH0_TRANS_COUNT = 8;
    DMA_CH0_CTRL_TRIG = DMA_CTRL_WORD_PIO0TX0;

    // Wait for DMA completion
    while (DMA_CH0_CTRL_TRIG & (1 << 24))
        ;

    // Print "ok" to indicate DMA completed all 8 transfers
    uart_putc('o');
    uart_putc('k');
    uart_putc('\r');
    uart_putc('\n');

    while (1)
        ;
}

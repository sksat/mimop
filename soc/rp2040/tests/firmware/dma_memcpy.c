// DMA memory-to-memory copy test for RP2040 emulator.
// Copies 16 bytes (4 words) from src to dst using DMA channel 0,
// then verifies and prints "ok\r\n" via UART.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define UART0_BASE        0x40034000
#define UART0_DR          (*(volatile uint32_t *)(UART0_BASE + 0x00))
#define UART0_CR          (*(volatile uint32_t *)(UART0_BASE + 0x30))

#define DMA_BASE          0x50000000
#define DMA_CH0_READ_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG  (*(volatile uint32_t *)(DMA_BASE + 0x0C))

// CTRL bits: EN=1 | DATA_SIZE=2(word)<<2 | INCR_READ=1<<4 | INCR_WRITE=1<<5 | TREQ_SEL=0x3F(unpaced)<<15
#define DMA_CTRL_WORD_UNPACED (0x01 | (2 << 2) | (1 << 4) | (1 << 5) | (0x3Fu << 15))

static volatile uint32_t src[4] = {0xDEAD0001, 0xDEAD0002, 0xDEAD0003, 0xDEAD0004};
static volatile uint32_t dst[4];

static void uart_putc(char c) {
    UART0_DR = (uint32_t)c;
}

static void uart_puts(const char *s) {
    while (*s) uart_putc(*s++);
}

void reset_handler(void) {
    // Wait for peripherals to come out of reset
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Enable UART0 TX
    UART0_CR = (1 << 0) | (1 << 8); // UARTEN | TXE

    // Configure DMA channel 0: src → dst, 4 words, unpaced
    DMA_CH0_READ_ADDR = (uint32_t)src;
    DMA_CH0_WRITE_ADDR = (uint32_t)dst;
    DMA_CH0_TRANS_COUNT = 4;
    DMA_CH0_CTRL_TRIG = DMA_CTRL_WORD_UNPACED; // triggers transfer

    // Wait for DMA completion (BUSY bit clears)
    while (DMA_CH0_CTRL_TRIG & (1 << 24))
        ;

    // Verify
    int ok = 1;
    for (int i = 0; i < 4; i++) {
        if (dst[i] != src[i]) {
            ok = 0;
            break;
        }
    }

    if (ok) {
        uart_puts("ok\r\n");
    } else {
        uart_puts("FAIL\r\n");
    }

    // Spin forever
    while (1)
        ;
}

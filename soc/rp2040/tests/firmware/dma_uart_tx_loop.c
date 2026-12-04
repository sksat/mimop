// Steady-state DREQ_UART0_TX paced byte DMA to UART0 DR (rp2040).
// The CPU does register-only work between BUSY polls and restarts the channel.
#include <stdint.h>

#define RESETS_RESET      (*(volatile uint32_t *)(0x4000C000 + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(0x4000C000 + 0x08))
#define UART0_BASE 0x40034000
#define UART0_DR_ADDR (UART0_BASE + 0x00)
#define UART0_IBRD (*(volatile uint32_t *)(UART0_BASE + 0x24))
#define UART0_FBRD (*(volatile uint32_t *)(UART0_BASE + 0x28))
#define UART0_LCR_H (*(volatile uint32_t *)(UART0_BASE + 0x2c))
#define UART0_CR (*(volatile uint32_t *)(UART0_BASE + 0x30))
#define UART0_DMACR (*(volatile uint32_t *)(UART0_BASE + 0x48))

#define DMA_BASE 0x50000000
#define DMA_CH0_READ_ADDR (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG (*(volatile uint32_t *)(DMA_BASE + 0x0c))
#define DMA_CTRL_BUSY (1u << 24)
// EN | byte size | increment read | DREQ_UART0_TX; write address stays at DR.
#define DMA_CTRL_UART_TX (1u | (1u << 4) | (20u << 15))

#define BYTES 256
static uint8_t message[BYTES];
volatile uint32_t sink;

static uint32_t work(uint32_t s) {
    for (uint32_t i = 0; i < 200; i++) {
        s = s * 1664525u + 1013904223u;
        s ^= s >> 13;
    }
    return s;
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;
    for (uint32_t i = 0; i < BYTES; i++) message[i] = (uint8_t)i;
    // 48 MHz clk_peri, 115200 baud, 8N1, UARTEN | TXE.
    UART0_IBRD = 26;
    UART0_FBRD = 3;
    UART0_LCR_H = 3u << 5;
    UART0_CR = 1u | (1u << 8);
    UART0_DMACR = 1u << 1;
    uint32_t s = 1;
    for (;;) {
        DMA_CH0_READ_ADDR = (uint32_t)message;
        DMA_CH0_WRITE_ADDR = UART0_DR_ADDR;
        DMA_CH0_TRANS_COUNT = BYTES;
        DMA_CH0_CTRL_TRIG = DMA_CTRL_UART_TX;
        do { s = work(s); } while (DMA_CH0_CTRL_TRIG & DMA_CTRL_BUSY);
        sink = s;
    }
}

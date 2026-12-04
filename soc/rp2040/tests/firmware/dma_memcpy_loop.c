// Steady-state unpaced DMA memcpy benchmark firmware for the RP2040 emulator.
//
// DMA channel 0 copies a 4096-word SRAM buffer to another SRAM buffer,
// unpaced (one word per tick). While the copy runs the CPU does
// register-only application work and checks DMA BUSY once per work chunk;
// when the copy is done it restarts it, so a channel transfers on most
// ticks. Unlike dma_memcpy.c this never finishes.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define DMA_BASE            0x50000000
#define DMA_CH0_READ_ADDR   (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG   (*(volatile uint32_t *)(DMA_BASE + 0x0C))
#define DMA_CTRL_BUSY       (1u << 24)
// EN | DATA_SIZE=word | INCR_READ | INCR_WRITE | TREQ_SEL=unpaced (0x3F)
#define DMA_CTRL_WORD_UNPACED (0x01u | (2u << 2) | (1u << 4) | (1u << 5) | (0x3Fu << 15))

#define WORDS 4096

static uint32_t src[WORDS];
static uint32_t dst[WORDS];
volatile uint32_t sink;

// Register-only application work between DMA polls.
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

    for (uint32_t i = 0; i < WORDS; i++) {
        src[i] = i * 0x9E3779B9u;
    }

    uint32_t s = 1;
    for (;;) {
        DMA_CH0_READ_ADDR = (uint32_t)src;
        DMA_CH0_WRITE_ADDR = (uint32_t)dst;
        DMA_CH0_TRANS_COUNT = WORDS;
        DMA_CH0_CTRL_TRIG = DMA_CTRL_WORD_UNPACED;
        do {
            s = work(s);
        } while (DMA_CH0_CTRL_TRIG & DMA_CTRL_BUSY);
        sink = s ^ dst[s & (WORDS - 1)];
    }
}

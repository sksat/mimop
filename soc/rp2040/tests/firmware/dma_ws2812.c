// DMA-fed WS2812 benchmark firmware for the RP2040 emulator.
//
// Steady-state DMA + PIO workload: the PIO program and clock are the same as
// pio_ws2812.c (pico-examples ws2812.pio, 800 kHz bit rate at 125 MHz,
// autopull at 24 bits, TX FIFO joined), but the TX FIFO is fed by DMA
// channel 0 paced by DREQ_PIO0_TX0, the way SDK LED drivers do. While a
// frame streams out the CPU renders the next frame into the other buffer,
// then runs register-only application work and checks DMA BUSY once per
// work chunk. When the frame is done the buffers swap and DMA restarts, so
// a channel is active on almost every tick.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#define WS2812_PIN        16
#define GPIO_CTRL(n)      (*(volatile uint32_t *)(IO_BANK0_BASE + (n)*8 + 4))

#define PIO0_BASE          0x50200000
#define PIO0_CTRL          (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_TXF0          (*(volatile uint32_t *)(PIO0_BASE + 0x010))
#define PIO0_INSTR_MEM(n)  (*(volatile uint32_t *)(PIO0_BASE + 0x048 + (n)*4))
#define PIO0_SM0_CLKDIV    (*(volatile uint32_t *)(PIO0_BASE + 0x0C8))
#define PIO0_SM0_EXECCTRL  (*(volatile uint32_t *)(PIO0_BASE + 0x0CC))
#define PIO0_SM0_SHIFTCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0D0))
#define PIO0_SM0_INSTR     (*(volatile uint32_t *)(PIO0_BASE + 0x0D8))
#define PIO0_SM0_PINCTRL   (*(volatile uint32_t *)(PIO0_BASE + 0x0DC))

#define DMA_BASE            0x50000000
#define DMA_CH0_READ_ADDR   (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG   (*(volatile uint32_t *)(DMA_BASE + 0x0C))
#define DMA_CTRL_BUSY       (1u << 24)
// EN | DATA_SIZE=word | INCR_READ | TREQ_SEL=DREQ_PIO0_TX0 (0)
#define DMA_CTRL_PIO0_TX0   (0x01u | (2u << 2) | (1u << 4) | (0u << 15))

static const uint16_t ws2812_program[4] = {0x6221, 0x1123, 0x1400, 0xa442};

#define NUM_PIXELS 16

static uint32_t frame[2][NUM_PIXELS];
volatile uint32_t sink;

static void render(uint32_t *buf, uint32_t t) {
    for (uint32_t i = 0; i < NUM_PIXELS; i++) {
        uint32_t x = (i + t) & 0xff;
        uint32_t g = (x * 3u) & 0xff;
        buf[i] = ((g << 16) | (x << 8) | (0xff - x)) << 8u;
    }
}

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

    GPIO_CTRL(WS2812_PIN) = 6; // FUNCSEL = PIO0

    for (int i = 0; i < 4; i++) {
        PIO0_INSTR_MEM(i) = ws2812_program[i];
    }

    PIO0_SM0_CLKDIV = (15u << 16) | (160u << 8); // 15.625
    PIO0_SM0_EXECCTRL = (3u << 12) | (0u << 7);  // wrap 3 -> 0
    // autopull, pull_thresh = 24, shift left, join TX FIFO
    PIO0_SM0_SHIFTCTRL = (1u << 17) | (24u << 25) | (1u << 30);
    // sideset_count = 1, sideset_base = set_base = pin, set_count = 1
    PIO0_SM0_PINCTRL = (1u << 29) | (WS2812_PIN << 10) | (WS2812_PIN << 5) | (1u << 26);
    PIO0_SM0_INSTR = 0xE081; // set pindirs, 1

    PIO0_CTRL = 0x01;

    DMA_CH0_WRITE_ADDR = (uint32_t)&PIO0_TXF0;
    uint32_t t = 0;
    uint32_t s = 1;
    render(frame[0], t);
    for (;;) {
        uint32_t cur = t & 1;
        DMA_CH0_READ_ADDR = (uint32_t)frame[cur];
        DMA_CH0_TRANS_COUNT = NUM_PIXELS;
        DMA_CH0_CTRL_TRIG = DMA_CTRL_PIO0_TX0;
        t++;
        render(frame[cur ^ 1], t);
        do {
            s = work(s);
        } while (DMA_CH0_CTRL_TRIG & DMA_CTRL_BUSY);
        sink = s;
    }
}

// PIO UART console on SM1 while DMA streams WS2812 frames to SM0.
//
// SM0 runs the ws2812 program of dma_ws2812.c (800 kHz, autopull at 24 bits,
// TX FIFO joined), fed by DMA channel 0 paced by DREQ_PIO0_TX0. SM1 runs the
// uart_tx program of pio_uart_tx.c at 115200 baud. The CPU prints a string
// forever the SDK way (spin on FSTAT.TXFULL of SM1, then write TXF1) and,
// once per string, restarts the next LED frame when DMA is no longer busy.
// A DMA channel is therefore active on almost every tick while the CPU
// polls the PIO status register.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#define WS2812_PIN        16
#define TX_PIN            4
#define GPIO_CTRL(n)      (*(volatile uint32_t *)(IO_BANK0_BASE + (n)*8 + 4))

#define PIO0_BASE          0x50200000
#define PIO0_CTRL          (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_FSTAT         (*(volatile uint32_t *)(PIO0_BASE + 0x004))
#define PIO0_TXF0          (*(volatile uint32_t *)(PIO0_BASE + 0x010))
#define PIO0_TXF1          (*(volatile uint32_t *)(PIO0_BASE + 0x014))
#define PIO0_INSTR_MEM(n)  (*(volatile uint32_t *)(PIO0_BASE + 0x048 + (n)*4))
#define PIO0_SM_CLKDIV(n)    (*(volatile uint32_t *)(PIO0_BASE + 0x0C8 + (n)*0x18))
#define PIO0_SM_EXECCTRL(n)  (*(volatile uint32_t *)(PIO0_BASE + 0x0CC + (n)*0x18))
#define PIO0_SM_SHIFTCTRL(n) (*(volatile uint32_t *)(PIO0_BASE + 0x0D0 + (n)*0x18))
#define PIO0_SM_INSTR(n)     (*(volatile uint32_t *)(PIO0_BASE + 0x0D8 + (n)*0x18))
#define PIO0_SM_PINCTRL(n)   (*(volatile uint32_t *)(PIO0_BASE + 0x0DC + (n)*0x18))

#define FSTAT_TXFULL_SM1   (1u << 17)

#define DMA_BASE            0x50000000
#define DMA_CH0_READ_ADDR   (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG   (*(volatile uint32_t *)(DMA_BASE + 0x0C))
#define DMA_CTRL_BUSY       (1u << 24)
// EN | DATA_SIZE=word | INCR_READ | TREQ_SEL=DREQ_PIO0_TX0 (0)
#define DMA_CTRL_PIO0_TX0   (0x01u | (2u << 2) | (1u << 4) | (0u << 15))

// ws2812.pio at offset 0 (jmp targets 0..3), uart_tx.pio at offset 4
// (its `jmp x--, 2` relocated to 6).
static const uint16_t ws2812_program[4] = {0x6221, 0x1123, 0x1400, 0xa442};
static const uint16_t uart_tx_program[4] = {0x9fa0, 0xf727, 0x6001, 0x0646};

#define NUM_PIXELS 16

static uint32_t frame[2][NUM_PIXELS];

static void render(uint32_t *buf, uint32_t t) {
    for (uint32_t i = 0; i < NUM_PIXELS; i++) {
        uint32_t x = (i + t) & 0xff;
        uint32_t g = (x * 3u) & 0xff;
        buf[i] = ((g << 16) | (x << 8) | (0xff - x)) << 8u;
    }
}

static void pio_uart_putc(char c) {
    while (PIO0_FSTAT & FSTAT_TXFULL_SM1)
        ;
    PIO0_TXF1 = (uint32_t)c;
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

    GPIO_CTRL(WS2812_PIN) = 6; // FUNCSEL = PIO0
    GPIO_CTRL(TX_PIN) = 6;

    for (int i = 0; i < 4; i++) {
        PIO0_INSTR_MEM(i) = ws2812_program[i];
        PIO0_INSTR_MEM(4 + i) = uart_tx_program[i];
    }

    // SM0: ws2812, clkdiv 15.625, wrap 3 -> 0, autopull 24, join TX.
    PIO0_SM_CLKDIV(0) = (15u << 16) | (160u << 8);
    PIO0_SM_EXECCTRL(0) = (3u << 12) | (0u << 7);
    PIO0_SM_SHIFTCTRL(0) = (1u << 17) | (24u << 25) | (1u << 30);
    PIO0_SM_PINCTRL(0) =
        (1u << 29) | (WS2812_PIN << 10) | (WS2812_PIN << 5) | (1u << 26);
    PIO0_SM_INSTR(0) = 0xE081; // set pindirs, 1

    // SM1: uart_tx, clkdiv 135.63, side_en, wrap 7 -> 4, shift right, join TX.
    PIO0_SM_CLKDIV(1) = (135u << 16) | (162u << 8);
    PIO0_SM_EXECCTRL(1) = (1u << 30) | (7u << 12) | (4u << 7);
    PIO0_SM_SHIFTCTRL(1) = (1u << 19) | (1u << 30);
    PIO0_SM_PINCTRL(1) = (2u << 29) | (TX_PIN << 10) | (TX_PIN << 5) | (1u << 26) |
                         (1u << 20) | TX_PIN;
    PIO0_SM_INSTR(1) = 0xE001; // set pins, 1 (line idles high)
    PIO0_SM_INSTR(1) = 0xE081; // set pindirs, 1
    PIO0_SM_INSTR(1) = 0x0004; // jmp 4 (program start)

    PIO0_CTRL = 0x03;

    DMA_CH0_WRITE_ADDR = (uint32_t)&PIO0_TXF0;
    uint32_t t = 0;
    render(frame[0], t);
    for (;;) {
        if (!(DMA_CH0_CTRL_TRIG & DMA_CTRL_BUSY)) {
            uint32_t cur = t & 1;
            DMA_CH0_READ_ADDR = (uint32_t)frame[cur];
            DMA_CH0_TRANS_COUNT = NUM_PIXELS;
            DMA_CH0_CTRL_TRIG = DMA_CTRL_PIO0_TX0;
            t++;
            render(frame[cur ^ 1], t);
        }
        pio_uart_puts("LEDs on SM0 via DMA, console on SM1\r\n");
    }
}

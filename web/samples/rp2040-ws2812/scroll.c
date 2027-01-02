// Scrolls "mimop" in moving colours over a 32x8 panel of WS2812 LEDs on GP16.
// The PIO program is pico-examples' ws2812.pio: 10 cycles per bit at 800 kHz.
#include <stdint.h>

#define REG(address) (*(volatile uint32_t *)(address))
#define RESETS 0x4000C000
#define RESETS_DONE REG(0x4000C008)
#define WATCHDOG_TICK REG(0x4005802C)
#define TIMERAWL REG(0x40054028)
#define GPIO_CTRL(pin) REG(0x40014004 + 8 * (pin))
#define PIO0(offset) REG(0x50200000 + (offset))

#define PIN 16
#define WIDTH 32
#define HEIGHT 8
#define FRAME_US 33333
#define FRAMES_PER_STEP 2

static const uint16_t program[4] = {0x6221, 0x1123, 0x1400, 0xa442};

// One byte per column, the top row in bit 0.
static const uint8_t text[] = {
    0x7C, 0x04, 0x18, 0x04, 0x78, 0, // m
    0x44, 0x7D, 0x40, 0,             // i
    0x7C, 0x04, 0x18, 0x04, 0x78, 0, // m
    0x38, 0x44, 0x44, 0x44, 0x38, 0, // o
    0x7C, 0x14, 0x14, 0x14, 0x08, 0, // p
    0, 0, 0, 0, 0, 0, 0, 0,
};

static void panel_init(void) {
    for (int i = 0; i < 4; i++) PIO0(0x48 + 4 * i) = program[i];
    PIO0(0x0C8) = (15u << 16) | (160u << 8);             // 125 MHz / 15.625
    PIO0(0x0CC) = 3u << 12;                              // wrap from 3 to 0
    PIO0(0x0D0) = (1u << 17) | (24u << 25) | (1u << 30); // pull every 24 bits, joined FIFO
    PIO0(0x0DC) = (1u << 29) | (PIN << 10) | (PIN << 5) | (1u << 26);
    PIO0(0x0D8) = 0xE081;                                // set pindirs, 1
    GPIO_CTRL(PIN) = 6;
    PIO0(0x000) = 1;
}

static void put_pixel(uint32_t grb) {
    while (PIO0(0x004) & (1u << 16)) {}
    PIO0(0x010) = grb << 8;
}

// Red, green and blue fade into each other as the hue goes from 0 to 191.
static uint32_t colour(unsigned hue) {
    unsigned up = (hue & 63) * 4, down = 255 - up;
    switch (hue >> 6) {
    case 0: return (up << 16) | (down << 8);
    case 1: return (down << 16) | up;
    default: return (up << 8) | down;
    }
}

void reset_handler(void) {
    REG(RESETS) = 0;
    while ((RESETS_DONE & 0x01ffffffu) != 0x01ffffffu) {}
    WATCHDOG_TICK = (1u << 9) | 12;
    panel_init();

    unsigned scroll = 0, hue = 0, frame = 0;
    uint32_t next = TIMERAWL;
    for (;;) {
        for (unsigned y = 0; y < HEIGHT; y++) {
            unsigned column = scroll, pixel_hue = hue + 4 * y;
            for (unsigned x = 0; x < WIDTH; x++) {
                while (pixel_hue >= 192) pixel_hue -= 192;
                put_pixel(text[column] >> y & 1 ? colour(pixel_hue) : 0x000004);
                if (++column == sizeof text) column = 0;
                pixel_hue += 5;
            }
        }
        if (++frame == FRAMES_PER_STEP) {
            frame = 0;
            if (++scroll == sizeof text) scroll = 0;
        }
        hue = hue < 3 ? 189 : hue - 3;
        next += FRAME_US;
        while ((int32_t)(TIMERAWL - next) < 0) {}
    }
}

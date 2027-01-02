// WS2812-style PIO benchmark firmware for the RP2040 emulator.
//
// The PIO program is pico-examples' ws2812.pio (T1=2, T2=5, T3=3, so 10 SM
// cycles per bit) with 1 side-set pin, autopull at 24 bits, TX FIFO joined
// (8 entries) and clkdiv 15.625 (800 kHz bit rate at 125 MHz). The CPU
// generates a colour pattern and feeds the TX FIFO the way the SDK's
// pio_sm_put_blocking does: spin on FSTAT.TXFULL, then write TXF0.
//
//   0: out x, 1        side 0 [2]   ; 0x6221
//   1: jmp !x, 3       side 1 [1]   ; 0x1123
//   2: jmp 0           side 1 [4]   ; 0x1400
//   3: nop             side 0 [4]   ; 0xa442  (mov y, y)
//   (wrap 3 -> 0)

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#ifndef WS2812_PIN
#define WS2812_PIN        16
#endif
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

static const uint16_t ws2812_program[4] = {0x6221, 0x1123, 0x1400, 0xa442};

#define NUM_PIXELS 8

static inline void put_pixel(uint32_t grb) {
    while (PIO0_FSTAT & FSTAT_TXFULL_SM0)
        ;
    PIO0_TXF0 = grb << 8u;
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

#ifdef POWER_PIN
    *(volatile uint32_t *)0xD0000014u = 1u << POWER_PIN;
    *(volatile uint32_t *)0xD0000024u = 1u << POWER_PIN;
    GPIO_CTRL(POWER_PIN) = 5; // FUNCSEL = SIO
#endif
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

    uint32_t t = 0;
    for (;;) {
        for (uint32_t i = 0; i < NUM_PIXELS; i++) {
#ifdef SINGLE_FRAME
            uint32_t x = i * 36;
#else
            uint32_t x = (i + t) & 0xff;
#endif
            uint32_t r = x;
            uint32_t g = (x * 3u) & 0xff;
            uint32_t b = 0xff - x;
            put_pixel((g << 16) | (r << 8) | b);
        }
#ifdef SINGLE_FRAME
        for (;;) __asm volatile("wfi");
#endif
        t++;
    }
}

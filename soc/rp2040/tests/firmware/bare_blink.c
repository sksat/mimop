// Bare-metal blink for RP2040 - no SDK, direct register access.
// Mimics the essential sequence of pico-sdk gpio_init() + gpio_put().

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#define GPIO25_CTRL       (*(volatile uint32_t *)(IO_BANK0_BASE + 25*8 + 4))

#define SIO_BASE          0xD0000000
#define GPIO_OUT_SET      (*(volatile uint32_t *)(SIO_BASE + 0x014))
#define GPIO_OE_SET       (*(volatile uint32_t *)(SIO_BASE + 0x024))

#define MARKER_ADDR       (*(volatile uint32_t *)0x20010000)

void reset_handler(void) {
    // Wait for peripherals to come out of reset
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Set GPIO25 function to SIO (function 5)
    GPIO25_CTRL = 5;

    // Enable GPIO25 output
    GPIO_OE_SET = (1u << 25);

    // Set GPIO25 high (LED on)
    GPIO_OUT_SET = (1u << 25);

    // Store success marker
    MARKER_ADDR = 0xCAFE;

    // Spin forever
    while (1)
        ;
}

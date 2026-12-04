// SDK-style 32-bit busy wait benchmark firmware for the RP2040 emulator.
//
// Mirrors pico-sdk's busy_wait_us_32: read TIMERAWL once, then spin while
// TIMERAWL - start < delay_us. Between waits the CPU toggles GPIO 25 through
// SIO, as a blink loop built on sleep_us / busy_wait_us_32 does. Each spin lap
// reads the free-running microsecond counter, so the read value changes every
// microsecond (125 ticks) and the loop is not a fixed point.

#include <stdint.h>

#define TIMER_BASE        0x40054000
#define TIMERAWL          (*(volatile uint32_t *)(TIMER_BASE + 0x28))

#define SIO_BASE          0xD0000000
#define SIO_GPIO_OE_SET   (*(volatile uint32_t *)(SIO_BASE + 0x024))
#define SIO_GPIO_OUT_XOR  (*(volatile uint32_t *)(SIO_BASE + 0x01C))

#define LED_PIN           25

// pico-sdk busy_wait_us_32 (src/rp2_common/hardware_timer/timer.c).
__attribute__((noinline)) static void busy_wait_us_32(uint32_t delay_us) {
    if (0 <= (int32_t)delay_us) {
        uint32_t start = TIMERAWL;
        while (TIMERAWL - start < delay_us)
            ;
    }
}

void reset_handler(void) {
    SIO_GPIO_OE_SET = 1u << LED_PIN;
    for (;;) {
        SIO_GPIO_OUT_XOR = 1u << LED_PIN;
        busy_wait_us_32(250);
    }
}

// 64-bit timer busy wait benchmark firmware for the RP2040 emulator.
//
// Alternates two 64-bit waits between SIO toggles of GPIO 25:
// - a wait built on the latched pair: TIMELR (latches the high word) then
//   TIMEHR, compared as one 64-bit value against the deadline;
// - pico-sdk's busy_wait_until: spin on TIMERAWH until the high word reaches
//   the deadline's, then on TIMERAWL while the high word stays equal.
// Every spin lap reads the free-running microsecond counter.

#include <stdint.h>

#define TIMER_BASE        0x40054000
#define TIMEHR            (*(volatile uint32_t *)(TIMER_BASE + 0x08))
#define TIMELR            (*(volatile uint32_t *)(TIMER_BASE + 0x0C))
#define TIMERAWH          (*(volatile uint32_t *)(TIMER_BASE + 0x24))
#define TIMERAWL          (*(volatile uint32_t *)(TIMER_BASE + 0x28))

#define SIO_BASE          0xD0000000
#define SIO_GPIO_OE_SET   (*(volatile uint32_t *)(SIO_BASE + 0x024))
#define SIO_GPIO_OUT_XOR  (*(volatile uint32_t *)(SIO_BASE + 0x01C))

#define LED_PIN           25

static inline uint64_t time_us_64_latched(void) {
    uint32_t lo = TIMELR;
    uint32_t hi = TIMEHR;
    return ((uint64_t)hi << 32) | lo;
}

__attribute__((noinline)) static void busy_wait_us_latched(uint64_t delay_us) {
    uint64_t target = time_us_64_latched() + delay_us;
    while (time_us_64_latched() < target)
        ;
}

// pico-sdk busy_wait_until (src/rp2_common/hardware_timer/timer.c).
__attribute__((noinline)) static void busy_wait_until(uint64_t target) {
    uint32_t hi_target = (uint32_t)(target >> 32u);
    uint32_t hi = TIMERAWH;
    while (hi < hi_target) {
        hi = TIMERAWH;
    }
    while (hi == hi_target && TIMERAWL < (uint32_t)target) {
        hi = TIMERAWH;
    }
}

void reset_handler(void) {
    SIO_GPIO_OE_SET = 1u << LED_PIN;
    for (;;) {
        SIO_GPIO_OUT_XOR = 1u << LED_PIN;
        busy_wait_us_latched(250);
        SIO_GPIO_OUT_XOR = 1u << LED_PIN;
        busy_wait_until(time_us_64_latched() + 250);
    }
}

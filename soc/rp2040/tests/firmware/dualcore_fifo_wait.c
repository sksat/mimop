// Core 0 producer spinning on SIO FIFO_ST while the consumer core sleeps.
//
// Core 0 pushes a counter with the SDK's `multicore_fifo_push_blocking`
// pattern: spin on FIFO_ST.RDY, write FIFO_WR, SEV. Core 1 is a rate-limited
// consumer in the style of an SDK `sleep_us` on core 1: it arms TIMER ALARM0,
// sleeps in WFE until the alarm interrupt, then drains eight words with
// `multicore_fifo_pop_blocking` (FIFO_ST.VLD check + WFE). The FIFO is full
// almost all the time, so core 0 spins on FIFO_ST while core 1 is asleep.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define TIMER_BASE        0x40054000
#define TIMER_ALARM0      (*(volatile uint32_t *)(TIMER_BASE + 0x10))
#define TIMER_TIMERAWL    (*(volatile uint32_t *)(TIMER_BASE + 0x28))
#define TIMER_INTR        (*(volatile uint32_t *)(TIMER_BASE + 0x34))
#define TIMER_INTE        (*(volatile uint32_t *)(TIMER_BASE + 0x38))
#define NVIC_ISER         (*(volatile uint32_t *)0xe000e100u)

#define FIFO_ST (*(volatile uint32_t *)0xd0000050u)
#define FIFO_WR (*(volatile uint32_t *)0xd0000054u)
#define FIFO_RD (*(volatile uint32_t *)0xd0000058u)

// Consumer wake-up period.
#define CONSUMER_PERIOD_US 20u

volatile uint32_t alarm_fired;
volatile uint32_t result;

static void push_blocking(uint32_t value) {
    while (!(FIFO_ST & 2u)) {}
    FIFO_WR = value;
    __asm volatile("sev" ::: "memory");
}

static uint32_t pop_blocking(void) {
    while (!(FIFO_ST & 1u)) __asm volatile("wfe" ::: "memory");
    return FIFO_RD;
}

// TIMER_IRQ_0, taken only by core 1 (core 0 never enables it).
void timer_irq0_handler(void) {
    TIMER_INTR = 1u;
    alarm_fired = 1u;
}

static void core1_sleep_us(uint32_t us) {
    alarm_fired = 0u;
    TIMER_ALARM0 = TIMER_TIMERAWL + us;
    while (!alarm_fired) __asm volatile("wfe" ::: "memory");
}

static void core1_main(void) {
    TIMER_INTE = 1u;
    NVIC_ISER = 1u;
    uint32_t sum = 0;
    for (;;) {
        core1_sleep_us(CONSUMER_PERIOD_US);
        for (int i = 0; i < 8; ++i) sum = sum * 31u + pop_blocking();
        result = sum;
    }
}

extern const uint32_t vectors[];

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    const uint32_t boot[] = {0, 0, 1, (uint32_t)vectors, 0x20041000u,
                             (uint32_t)core1_main | 1u};
    for (unsigned i = 0; i < 6;) {
        // The ROM sends a ready zero at power-on. Match the SDK launch loop:
        // drain it before each zero command, then wake a ROM FIFO-space wait.
        if (boot[i] == 0) {
            while (FIFO_ST & 1u) (void)FIFO_RD;
            __asm volatile("sev" ::: "memory");
        }
        push_blocking(boot[i]);
        if (pop_blocking() == boot[i]) ++i;
        else i = 0;
    }

    uint32_t x = 0;
    for (;;) push_blocking(x++);
}

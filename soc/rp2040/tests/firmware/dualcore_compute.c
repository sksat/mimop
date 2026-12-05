// Deterministic two-core copy/hash workload with SDK-style FIFO waits.
#include <stdint.h>

#define N 32
#define FIFO_ST (*(volatile uint32_t *)0xd0000050u)
#define FIFO_WR (*(volatile uint32_t *)0xd0000054u)
#define FIFO_RD (*(volatile uint32_t *)0xd0000058u)

static uint32_t src[2][N];
static uint32_t dst[2][N];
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

__attribute__((noinline)) static uint32_t mix(uint32_t h, uint32_t v) {
    h = (h ^ v) * 0x01000193u;
    return h ^ (h >> 13);
}

__attribute__((noinline)) static void copy_words(uint32_t *d, const uint32_t *s) {
    for (int i = 0; i < N; ++i) d[i] = s[i];
}

static void compute(unsigned core) {
    uint32_t seed = core + 1;
    for (int i = 0; i < N; ++i) {
        seed = seed * 1103515245u + 12345u;
        src[core][i] = seed;
    }
    for (;;) {
        copy_words(dst[core], src[core]);
        uint32_t h = seed;
        for (int i = 0; i < N; ++i) {
            h = mix(h, dst[core][i]);
            // Keep the producer slower so core0 exercises the WFE wait.
            if (core) h = mix(h, (uint32_t)i);
        }
        if (core) push_blocking(h);
        else {
            h = mix(h, pop_blocking());
            result = h;
        }
        src[core][h & (N - 1)] = h;
        seed = h;
    }
}

static void core1_main(void) { compute(1); }

void reset_handler(void) {
    const uint32_t boot[] = {0, 0, 1, 0x20000000u, 0x20041000u,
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
    compute(0);
}

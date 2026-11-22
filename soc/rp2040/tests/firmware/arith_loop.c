// Instruction-heavy CPU workload with SRAM copies and stack traffic.
#include <stdint.h>

#define N 64
static uint32_t src[N];
static uint32_t dst[N];
volatile uint32_t result;

__attribute__((noinline)) static uint32_t mix(uint32_t h, uint32_t v) {
    h ^= v;
    h *= 0x01000193u;
    return h ^ (h >> 13);
}

__attribute__((noinline)) static void copy_words(uint32_t *d, const uint32_t *s, int n) {
    for (int i = 0; i < n; i++) d[i] = s[i];
}

void reset_handler(void) {
    uint32_t seed = 1;
    for (int i = 0; i < N; i++) {
        seed = seed * 1103515245u + 12345u;
        src[i] = seed;
    }
    for (;;) {
        copy_words(dst, src, N);
        uint32_t h = 0x811c9dc5u;
        for (int i = 0; i < N; i++) h = mix(h, dst[i]);
        src[h & (N - 1)] = h;
        result = h;
    }
}

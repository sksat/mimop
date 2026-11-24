// Multi-word transfer workload (Cortex-M33) in a steady loop:
// - a word-block copy built from LDMIA / STMIA (inline asm, so the
//   instruction mix does not depend on GCC's memcpy idiom recognition),
// - tree(): GCC 13.2.1 uses push {r4-r6, lr} / pop {r4-r6, pc},
// - copy16(): push {r4,r5,r6} / pop {r4,r5,r6}, plus LDM/STM copies,
// - wide(): stmdb sp!, {r4-r10, lr} / ldmia.w sp!, {r4-r10, pc}.
// GCC 16 can use push {r4, lr} and sub sp in tree(). The exact mix depends
// on the toolchain; the icount fingerprint pins the loaded instruction mix.
#include <stdint.h>

#define WORDS 64
static uint32_t src[WORDS];
static uint32_t dst[WORDS];
volatile uint32_t sink;

// Copy `n16` 16-byte blocks with LDMIA / STMIA (4 registers each).
__attribute__((noinline)) static void copy16(uint32_t *d, const uint32_t *s, uint32_t n16) {
    __asm__ volatile(
        "1:\n\t"
        "ldmia %[s]!, {r3, r4, r5, r6}\n\t"
        "stmia %[d]!, {r3, r4, r5, r6}\n\t"
        "subs %[n], #1\n\t"
        "bne 1b\n\t"
        : [d] "+r"(d), [s] "+r"(s), [n] "+r"(n16)
        :
        : "r3", "r4", "r5", "r6", "memory", "cc");
}

__attribute__((noinline)) static uint32_t mix(uint32_t a, uint32_t b) {
    return (a ^ (b >> 3)) + (b << 5) + 0x9e3779b9u;
}

// Binary call tree: 2^(depth+1) - 1 non-leaf / leaf calls.
__attribute__((noinline)) static uint32_t tree(uint32_t depth, uint32_t x) {
    if (depth == 0) return x * 3u + 1u;
    uint32_t a = tree(depth - 1, x ^ depth);
    uint32_t b = tree(depth - 1, a + depth);
    return a ^ (b << 1);
}

// Eight values live across calls; GCC 13.2.1 saves r4-r10, not r11.
__attribute__((noinline)) static uint32_t wide(const uint32_t *p) {
    uint32_t a = p[0], b = p[1], c = p[2], d = p[3];
    uint32_t e = p[4], f = p[5], g = p[6], h = p[7];
    uint32_t s = mix(a, b);
    s = mix(s, c + e);
    s = mix(s, d + f);
    return s ^ a ^ b ^ c ^ d ^ e ^ f ^ g ^ h;
}

void reset_handler(void) {
    for (uint32_t i = 0; i < WORDS; i++) src[i] = i * 0x01010101u;
    uint32_t round = 0;
    for (;;) {
        copy16(dst, src, WORDS / 4);
        uint32_t h = tree(4, round);
        h ^= wide(&dst[round & 7]);
        copy16(src, dst, WORDS / 4);
        src[round & (WORDS - 1)] = h;
        sink = h;
        round++;
    }
}

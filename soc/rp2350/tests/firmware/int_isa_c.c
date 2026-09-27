// Thumb-32 integer ISA E2E (Phase R-4). Compiled by testkit's
// build_m33_c (arm-none-eabi-gcc -mcpu=cortex-m33 -mthumb -O2 -nostdlib
// -ffreestanding) and run on Rp2350System by tests/int_isa_e2e.rs, which
// recomputes every expected value in Rust. The functions are noinline and
// read their inputs through volatile globals so gcc cannot constant-fold
// them; each one targets a compiler idiom that used to decode as
// Undefined on the RP2350 core:
//
//   64-bit multiply        UMULL + MLA            (mul64)
//   widening multiply      SMULL / UMULL          (smul, umul)
//   multiply-accumulate    UMLAL / SMLAL / MLS    (mac, smac, msub)
//   variable shifts        LSL.W/LSR.W/ASR.W reg  (shifts, shl64, shr64)
//   switch jump tables     TBB / TBH              (sw_small, sw_large)
//   struct copies          LDM/STM, LDRD/STRD     (copy_struct)
//   prologue / epilogue    PUSH.W / POP.W {.., pc}(many_regs)
//   atomic increment       LDREX/STREX, LDAEX/STLEX (atomic_inc)
//   extends                UXTB.W / SXTH.W / UXTAH (extend_mix)
//
// The exact instruction selection is pinned by the Rust test, which
// disassembles the ELF and asserts each mnemonic is present.

#include <stdint.h>

struct S {
    uint32_t a, b, c, d;
    uint64_t e;
    uint32_t f, g;
};

volatile uint32_t in_u32[8];
volatile uint64_t in_u64[4];
volatile uint32_t counter;
uint32_t results[64];
struct S src_struct, dst_struct;

__attribute__((noinline)) uint64_t mul64(uint64_t a, uint64_t b) { return a * b; }
__attribute__((noinline)) int64_t smul(int32_t a, int32_t b) { return (int64_t)a * b; }
__attribute__((noinline)) uint64_t umul(uint32_t a, uint32_t b) { return (uint64_t)a * b; }
__attribute__((noinline)) uint64_t mac(uint64_t acc, uint32_t a, uint32_t b) {
    return acc + (uint64_t)a * b;
}
__attribute__((noinline)) int64_t smac(int64_t acc, int32_t a, int32_t b) {
    return acc + (int64_t)a * b;
}
__attribute__((noinline)) uint32_t msub(uint32_t acc, uint32_t a, uint32_t b) {
    return acc - a * b;
}
__attribute__((noinline)) uint32_t shifts(uint32_t x, uint32_t n, int32_t s) {
    return (x << n) ^ (x >> n) ^ (uint32_t)(s >> n);
}
__attribute__((noinline)) uint64_t shl64(uint64_t x, uint32_t n) { return x << n; }
__attribute__((noinline)) int64_t shr64(int64_t x, uint32_t n) { return x >> n; }

__attribute__((noinline)) uint32_t sw_small(uint32_t x) {
    switch (x) {
    case 0: return 0x11;
    case 1: return in_u32[0] + 3;
    case 2: return 0x33;
    case 3: return in_u32[1] * 5;
    case 4: return 0x55;
    case 5: return in_u32[2] ^ 0x66;
    case 6: return 0x77;
    case 7: return in_u32[3] - 9;
    default: return 0xEE;
    }
}

// Large case bodies push the jump offsets past a byte -> TBH.
#define BODY(k) { uint32_t v = in_u32[(k) & 7]; \
    for (int i = 0; i < 3; i++) { v = v * (k + 3) + in_u32[(i + k) & 7]; \
    v ^= v >> ((k) + 1); v += in_u32[(k + 5) & 7] << (i + 1); } return v + (k); }
__attribute__((noinline, optimize("no-unroll-loops"))) uint32_t sw_large(uint32_t x) {
    switch (x) {
    case 0: BODY(0)
    case 1: BODY(1)
    case 2: BODY(2)
    case 3: BODY(3)
    case 4: BODY(4)
    case 5: BODY(5)
    case 6: BODY(6)
    case 7: BODY(7)
    case 8: BODY(8)
    case 9: BODY(9)
    case 10: BODY(10)
    case 11: BODY(11)
    case 12: BODY(12)
    case 13: BODY(13)
    case 14: BODY(14)
    case 15: BODY(15)
    case 16: BODY(16)
    case 17: BODY(17)
    case 18: BODY(18)
    case 19: BODY(19)
    default: return 0xDEAD;
    }
}

__attribute__((noinline)) void copy_struct(struct S *d, const struct S *s) { *d = *s; }

// Enough live values across a call to force a PUSH.W/POP.W {.., pc}.
__attribute__((noinline)) uint32_t leaf(uint32_t x) { return x * 3 + 1; }
__attribute__((noinline)) uint32_t many_regs(uint32_t a, uint32_t b) {
    uint32_t v0 = in_u32[0] + a, v1 = in_u32[1] + b, v2 = in_u32[2] ^ a, v3 = in_u32[3] ^ b;
    uint32_t v4 = in_u32[4] - a, v5 = in_u32[5] - b, v6 = in_u32[6] | a, v7 = in_u32[7] | b;
    uint32_t r = leaf(a ^ b);
    return (v0 * 1) + (v1 * 2) + (v2 * 3) + (v3 * 4) + (v4 * 5) + (v5 * 6) + (v6 * 7) +
           (v7 * 8) + r;
}

// SEQ_CST lowers to LDAEX/STLEX, RELAXED to plain LDREX/STREX.
__attribute__((noinline)) uint32_t atomic_inc(void) {
    __atomic_fetch_add(&counter, 1, __ATOMIC_RELAXED);
    return __atomic_fetch_add(&counter, 1, __ATOMIC_SEQ_CST);
}

__attribute__((noinline)) uint32_t extend_mix(uint32_t x, uint32_t y) {
    uint8_t b = (uint8_t)(x >> 8);
    int16_t h = (int16_t)(x >> 16);
    uint16_t uh = (uint16_t)y;
    return (uint32_t)b + (uint32_t)(int32_t)h + (y + uh);
}

void run_all(void) {
    uint32_t *r = results;
    uint64_t v;
    int64_t s;

    v = mul64(in_u64[0], in_u64[1]);
    *r++ = (uint32_t)v; *r++ = (uint32_t)(v >> 32);
    s = smul((int32_t)in_u32[4], (int32_t)in_u32[5]);
    *r++ = (uint32_t)s; *r++ = (uint32_t)((uint64_t)s >> 32);
    v = umul(in_u32[6], in_u32[7]);
    *r++ = (uint32_t)v; *r++ = (uint32_t)(v >> 32);
    v = mac(in_u64[2], in_u32[6], in_u32[7]);
    *r++ = (uint32_t)v; *r++ = (uint32_t)(v >> 32);
    s = smac((int64_t)in_u64[3], (int32_t)in_u32[4], (int32_t)in_u32[5]);
    *r++ = (uint32_t)s; *r++ = (uint32_t)((uint64_t)s >> 32);
    *r++ = msub(in_u32[0], in_u32[1], in_u32[2]);
    for (uint32_t n = 0; n < 4; n++) {
        *r++ = shifts(in_u32[3], n * 9 + 1, (int32_t)in_u32[4]);
    }
    v = shl64(in_u64[0], in_u32[0] & 63);
    *r++ = (uint32_t)v; *r++ = (uint32_t)(v >> 32);
    s = shr64((int64_t)in_u64[1], in_u32[1] & 63);
    *r++ = (uint32_t)s; *r++ = (uint32_t)((uint64_t)s >> 32);
    for (uint32_t k = 0; k < 10; k += 3) {
        *r++ = sw_small(k);
    }
    for (uint32_t k = 0; k < 22; k += 7) {
        *r++ = sw_large(k);
    }
    copy_struct(&dst_struct, &src_struct);
    *r++ = dst_struct.a ^ dst_struct.b ^ dst_struct.c ^ dst_struct.d ^ (uint32_t)dst_struct.e ^
           (uint32_t)(dst_struct.e >> 32) ^ dst_struct.f ^ dst_struct.g;
    *r++ = many_regs(in_u32[2], in_u32[3]);
    for (int i = 0; i < 5; i++) {
        (void)atomic_inc();
    }
    *r++ = counter;
    *r++ = extend_mix(in_u32[5], in_u32[6]);
    results[63] = (uint32_t)(r - results); // number of results written
}

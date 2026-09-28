// FPSCR fidelity E2E (Phase R-4 FPU): rounding modes, cumulative exception
// flags, FZ, DN and AHP driven from C. Compiled by
// essiun_testkit::firmware::build_m33_c_hardfp_with_libs(.., ["-lm"]) with
//   -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 -mfp16-format=ieee -fno-math-errno
// and linked against newlib's hard-float libm for <fenv.h> (fesetround /
// fegetround / feclearexcept / fetestexcept are VMRS/VMSR sequences on
// this multilib). FZ / DN / AHP have no <fenv.h> interface, so they are set
// with an inline-asm VMSR. `fpscr_c_startup.s` enables CP10/CP11, calls
// `run_all(out)` (out = 0x2003_0000) and parks.
//
// Every result is stored as a raw 32-bit word into `out[]`;
// tests/vfp_c_e2e.rs recomputes each expected value on the host (with the
// independent pseudocode reference model for the directed modes).

#include <fenv.h>

typedef unsigned int u32;
typedef int i32;

// Keep operands opaque so GCC cannot constant-fold, and order them against
// the <fenv.h> calls ("memory" makes the asm a compiler barrier).
#define OPAQUE(x) __asm__ volatile("" : "+t"(x)::"memory")

static inline u32 bits(float f) {
    union {
        float f;
        u32 u;
    } v = {.f = f};
    return v.u;
}

static inline float from_bits(u32 u) {
    union {
        u32 u;
        float f;
    } v = {.u = u};
    return v.f;
}

static inline u32 get_fpscr(void) {
    u32 v;
    __asm__ volatile("vmrs %0, fpscr" : "=r"(v)::"memory");
    return v;
}

static inline void set_fpscr(u32 v) {
    __asm__ volatile("vmsr fpscr, %0" ::"r"(v) : "memory");
}

static const int modes[4] = {FE_TONEAREST, FE_UPWARD, FE_DOWNWARD, FE_TOWARDZERO};

void run_all(volatile u32 *out) {
    int n = 0;

    // Per rounding mode: 1/3, sqrt(2), (float)(2^24 + 1), fma(a, a, -1)
    // with a = 1 + 2^-23, rintf(2.5) / nearbyintf(-2.5) (VRINTX / VRINTR),
    // vcvtr.s32 of -2.5, then the flags accumulated by all of them.
    for (int i = 0; i < 4; i++) {
        fesetround(modes[i]);
        feclearexcept(FE_ALL_EXCEPT);
        out[n++] = (u32)fegetround();

        float one = 1.0f, three = 3.0f;
        OPAQUE(one);
        OPAQUE(three);
        float q = one / three;
        OPAQUE(q);
        out[n++] = bits(q);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        float two = 2.0f;
        OPAQUE(two);
        float r = __builtin_sqrtf(two);
        OPAQUE(r);
        out[n++] = bits(r);

        i32 big = 16777217;
        __asm__ volatile("" : "+r"(big)::"memory");
        float c = (float)big;
        OPAQUE(c);
        out[n++] = bits(c);

        float a = from_bits(0x3F800001), m1 = -1.0f;
        OPAQUE(a);
        OPAQUE(m1);
        float fm = __builtin_fmaf(a, a, m1);
        OPAQUE(fm);
        out[n++] = bits(fm);

        feclearexcept(FE_ALL_EXCEPT);
        float h = 2.5f, mh = -2.5f;
        OPAQUE(h);
        OPAQUE(mh);
        float rn = __builtin_nearbyintf(mh); // VRINTR: no Inexact
        OPAQUE(rn);
        out[n++] = bits(rn);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);
        float rx = __builtin_rintf(h); // VRINTX: Inexact
        OPAQUE(rx);
        out[n++] = bits(rx);
        float cv;
        __asm__ volatile("vcvtr.s32.f32 %0, %1" : "=t"(cv) : "t"(mh) : "memory");
        out[n++] = bits(cv);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);
    }

    // Exception flags, round to nearest. Every operand is re-made opaque
    // after the flags are cleared so the operation cannot be hoisted above
    // the clear.
    fesetround(FE_TONEAREST);
    {
        float one = 1.0f, zero = 0.0f, max = from_bits(0x7F7FFFFF), two = 2.0f;
        float min = from_bits(0x00800000), three = 3.0f, nan = from_bits(0x7FC00000);
        float big = 3e9f;
        float x;

        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(one);
        OPAQUE(zero);
        x = one / zero;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(zero);
        x = zero / zero;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(max);
        OPAQUE(two);
        x = max * two;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(min);
        OPAQUE(three);
        x = min / three;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        // Quiet compare (==, VCMP) vs signalling compare (<, VCMPE).
        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(nan);
        OPAQUE(one);
        u32 eq = nan == one;
        __asm__ volatile("" : "+r"(eq)::"memory");
        out[n++] = eq;
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);
        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(nan);
        OPAQUE(one);
        u32 lt = nan < one;
        __asm__ volatile("" : "+r"(lt)::"memory");
        out[n++] = lt;
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);

        // Out-of-range float → int: saturates, Invalid.
        feclearexcept(FE_ALL_EXCEPT);
        OPAQUE(big);
        i32 sat = (i32)big;
        __asm__ volatile("" : "+r"(sat)::"memory");
        out[n++] = (u32)sat;
        out[n++] = (u32)fetestexcept(FE_ALL_EXCEPT);
    }

    // FZ: a denormal input is flushed (IDC), a tiny result is flushed to
    // zero (UFC). FZ has no <fenv.h> interface: raw VMSR / VMRS.
    {
        float den = from_bits(0x00001234), one = 1.0f, min = from_bits(0x00800000), two = 2.0f;
        set_fpscr(1u << 24);
        OPAQUE(den);
        OPAQUE(one);
        float x = den + one;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = get_fpscr();
        set_fpscr(1u << 24);
        OPAQUE(min);
        OPAQUE(two);
        x = min / two;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = get_fpscr();
    }

    // DN: NaN results are the default NaN.
    {
        float qn = from_bits(0xFFC01234), one = 1.0f;
        set_fpscr(0);
        OPAQUE(qn);
        OPAQUE(one);
        float x = qn + one;
        OPAQUE(x);
        out[n++] = bits(x);
        set_fpscr(1u << 25);
        OPAQUE(qn);
        OPAQUE(one);
        x = qn + one;
        OPAQUE(x);
        out[n++] = bits(x);
        out[n++] = get_fpscr();
    }

    // AHP: alternative half precision for VCVTB (inline asm so the
    // conversions are ordered after the VMSR).
    {
        float big = 65536.0f, inf = from_bits(0x7F800000);
        float hb = 0.0f, hi = 0.0f, back;
        set_fpscr(1u << 26);
        __asm__ volatile("vcvtb.f16.f32 %0, %1" : "+t"(hb) : "t"(big) : "memory");
        __asm__ volatile("vcvtb.f16.f32 %0, %1" : "+t"(hi) : "t"(inf) : "memory");
        __asm__ volatile("vcvtb.f32.f16 %0, %1" : "=t"(back) : "t"(hb) : "memory");
        out[n++] = get_fpscr();
        out[n++] = bits(hb) & 0xFFFF;
        out[n++] = bits(hi) & 0xFFFF;
        out[n++] = bits(back);
        set_fpscr(0);
    }

    out[n] = 0xC0FFEE00u | (u32)n;
}

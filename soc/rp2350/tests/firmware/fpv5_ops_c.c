// FPv5-SP-D16 completeness E2E (Phase R-4 FPU). Compiled by
// essiun_testkit::firmware::build_m33_c_hardfp with
//   -O2 -mfloat-abi=hard -mfpu=fpv5-sp-d16 -mfp16-format=ieee -fno-math-errno
// so GCC emits the FP instructions the libc/libgcc decode audit found
// missing: VRINT{A,M,P,R,Z,X}, VCVTA, VSEL, VMAXNM/VMINNM, fixed-point VCVT,
// VCVTB, VPUSH/VPOP and VLDMIA!. The encodings GCC never selects on its own
// (VRINTN, VCVTN/VCVTM, D-list VSTMDB/VLDMIA, VLDR/VSTR.64, 64-bit and
// scalar VMOV) are pinned with inline asm. `fpv5_ops_c_startup.s` enables
// CP10/CP11, calls `run_all(out)` (out = 0x2003_0000) and parks.
//
// Every result is stored as a raw 32-bit word into `out[]` (volatile, so
// GCC keeps plain STRs); tests/vfp_c_e2e.rs recomputes each expected value
// on the host.
//
// Scope note: soft-float double arithmetic (libgcc __aeabi_dmul & co.) and
// aggregate copies are deliberately avoided — they need integer Thumb-2
// encodings (UMULL/UMLAL, register-shift LSL.W, STRD/LDRD, STMIA.W) that
// are tracked separately from the FP work.

typedef unsigned int u32;
typedef int i32;

// Keep operands opaque so GCC cannot constant-fold the operations away.
#define OPAQUE(x) __asm__ volatile("" : "+t"(x))

static inline u32 bits(float f) {
    union {
        float f;
        u32 u;
    } v = {.f = f};
    return v.u;
}

// Register pressure across a call forces S16-S31 to be saved with VPUSH/VPOP.
__attribute__((noinline)) float clobber(float a) {
    __asm__ volatile("" ::: "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10",
                     "s11", "s12", "s13", "s14", "s15");
    return a * 2.0f;
}

__attribute__((noinline)) float keep_live(float a, float b, float c, float d) {
    float x = clobber(a);
    float y = clobber(b);
    return x + y + c * d + a * b;
}

__attribute__((noinline)) i32 to_q16(float f) {
    return (i32)(f * 65536.0f); // VCVT.S32.F32 #16
}

__attribute__((noinline)) float from_q16(i32 q) {
    return (float)q / 65536.0f; // VCVT.F32.S32 #16
}

__attribute__((noinline)) float sel_gt(float a, float b, float x, float y) {
    return a > b ? x : y; // VSELGT
}

__attribute__((noinline)) float sel_ge(float a, float b, float x, float y) {
    return a >= b ? x : y; // VSELGE
}

__attribute__((noinline)) float sel_eq(float a, float b, float x, float y) {
    return a == b ? x : y; // VSELEQ
}

static inline float rint_n(float a) {
    float r;
    __asm__("vrintn.f32 %0, %1" : "=t"(r) : "t"(a));
    return r;
}

static inline u32 cvt_n_u32(float a) {
    float r;
    __asm__("vcvtn.u32.f32 %0, %1" : "=t"(r) : "t"(a));
    return bits(r);
}

static inline u32 cvt_m_s32(float a) {
    float r;
    __asm__("vcvtm.s32.f32 %0, %1" : "=t"(r) : "t"(a));
    return bits(r);
}

// D-register traffic: D4 = {a, b}, D5 = {b, a} built with the two 64-bit
// VMOV forms, spilled with VSTMDB! and reloaded with VLDMIA!, copied
// through VSTR.64/VLDR.64, then read back with 64-bit and scalar VMOV.
// out[0..6] = {D5 lo, D5 hi, D4[1], final base offset, D6 lo, D6 hi}.
__attribute__((noinline)) void dregs(volatile u32 *buf, volatile u32 *out) {
    __asm__ volatile(
        "vmov    d4, %[a], %[b]\n\t"
        "vmov    s10, s11, %[b], %[a]\n\t"
        "add     r12, %[buf], #16\n\t"
        "vstmdb  r12!, {d4-d5}\n\t"
        "vmov.f32 s8, #1.0\n\t"
        "vmov.f32 s9, #1.0\n\t"
        "vmov.f32 s10, #1.0\n\t"
        "vmov.f32 s11, #1.0\n\t"
        "vldmia  r12!, {d4-d5}\n\t"
        "vmov    r2, r3, d5\n\t"
        "str     r2, [%[out]]\n\t"
        "str     r3, [%[out], #4]\n\t"
        // vmov.32 r2, d4[1]: valid FP ("scalar to core register") but GAS
        // only accepts it for double-precision FPUs.
        ".inst.w 0xee342b10\n\t"
        "str     r2, [%[out], #8]\n\t"
        "sub     r12, r12, %[buf]\n\t"
        "str     r12, [%[out], #12]\n\t"
        "vstr    d4, [%[buf], #16]\n\t"
        "vldr    d6, [%[buf], #16]\n\t"
        "vmov    r2, s12\n\t"
        "str     r2, [%[out], #16]\n\t"
        "vmov    r2, s13\n\t"
        "str     r2, [%[out], #20]\n\t"
        :
        : [buf] "r"(buf), [out] "r"(out), [a] "r"(0x7F800001u), [b] "r"(0x80000000u)
        : "r2", "r3", "r12", "s8", "s9", "s10", "s11", "s12", "s13", "memory");
}

void run_all(volatile u32 *out) {
    u32 i = 0;
    float v[] = {2.5f, -2.5f, -0.3f, 1.75f, -1.75f};
    for (u32 k = 0; k < 5; k++) {
        float a = v[k];
        OPAQUE(a);
        out[i++] = bits(__builtin_roundf(a));     // VRINTA
        out[i++] = bits(__builtin_floorf(a));     // VRINTM
        out[i++] = bits(__builtin_ceilf(a));      // VRINTP
        out[i++] = bits(__builtin_truncf(a));     // VRINTZ
        out[i++] = bits(__builtin_rintf(a));      // VRINTX
        out[i++] = bits(__builtin_nearbyintf(a)); // VRINTR
        out[i++] = bits(rint_n(a));               // VRINTN
        out[i++] = (u32)__builtin_lroundf(a);     // VCVTA.S32
        out[i++] = (u32)(i32)__builtin_floorf(a); // VRINTM + VCVT.S32
        out[i++] = (u32)(i32)__builtin_ceilf(a);  // VRINTP + VCVT.S32
        out[i++] = cvt_n_u32(a);                  // VCVTN.U32
        out[i++] = cvt_m_s32(a);                  // VCVTM.S32
    }

    // IEEE 754-2008 maxNum/minNum with a quiet NaN and signed zeros.
    float one = 1.0f, nan = __builtin_nanf(""), mz = -0.0f, pz = 0.0f;
    OPAQUE(one);
    OPAQUE(nan);
    OPAQUE(mz);
    OPAQUE(pz);
    out[i++] = bits(__builtin_fmaxf(one, nan));
    out[i++] = bits(__builtin_fminf(nan, one));
    out[i++] = bits(__builtin_fmaxf(mz, pz));
    out[i++] = bits(__builtin_fminf(pz, mz));

    // VSEL.
    out[i++] = bits(sel_gt(2.0f, 1.0f, 10.0f, 20.0f));
    out[i++] = bits(sel_gt(1.0f, 1.0f, 10.0f, 20.0f));
    out[i++] = bits(sel_ge(1.0f, 1.0f, 10.0f, 20.0f));
    out[i++] = bits(sel_eq(1.0f, 2.0f, 10.0f, 20.0f));

    // Fixed point.
    out[i++] = (u32)to_q16(-1.5f);
    out[i++] = (u32)to_q16(40000.0f); // saturates on ARM
    out[i++] = bits(from_q16(-98304));
    out[i++] = bits(from_q16(1));

    // Half precision (VCVTB).
    __fp16 h = 3.140625f;
    OPAQUE(h);
    out[i++] = bits((float)h);
    float big = 70000.0f;
    OPAQUE(big);
    __fp16 hb = (__fp16)big;
    out[i++] = bits((float)hb); // overflow → +inf

    // Callee-saved spills (VPUSH/VPOP).
    out[i++] = bits(keep_live(1.5f, 2.5f, 3.0f, 4.0f));

    volatile u32 buf[6];
    dregs(buf, &out[i]);
    i += 6;
    out[i++] = buf[0];
    out[i++] = buf[3];

    out[i] = 0xC0FFEE00u | i; // completion marker (index-tagged)
}

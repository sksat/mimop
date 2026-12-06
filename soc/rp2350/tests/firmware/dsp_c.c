// DSP extension E2E (Phase R-4). Compiled by testkit's build_m33_c
// (arm-none-eabi-gcc -mcpu=cortex-m33 -mthumb -O2 -nostdlib
// -ffreestanding; cortex-m33 enables +dsp by default) and run on
// Rp2350System by tests/dsp_e2e.rs, which recomputes every value with the
// ARM ARM pseudocode model in cpu/cortex-m/tests/support/dsp_ref.rs.
//
// ACLE intrinsics (arm_acle.h) are used wherever one exists: all 36
// parallel add/subtract forms, SEL, QADD/QSUB/QDBL, SSAT16/USAT16,
// USAD8/USADA8, SXTB16/SXTAB16/UXTB16/UXTAB16, SMLA<x><y>, SMLAW<y>,
// SMUAD/SMUSD/SMLAD/SMLSD{X}, SMLALD/SMLSLD{X}. GE is observed through
// __sel (GCC orders the GE-setting builtins before SEL) and Q through
// __saturation_occurred. Instructions with no intrinsic (SMUL<x><y>,
// SMULW<y>, SMLAL<x><y>, QDADD/QDSUB, PKHBT/PKHTB, the rotated extends,
// SMMUL/SMMLA/SMMLS{R}, MSR APSR_g) use inline asm; where the asm must
// observe Q it clears Q, runs the instruction and reads APSR in one asm
// block. The results are appended to results[] in the order the Rust test
// regenerates them.

#include <arm_acle.h>
#include <stdint.h>

#if !defined(__ARM_FEATURE_DSP) || !defined(__ARM_FEATURE_SIMD32) || !defined(__ARM_FEATURE_QBIT)
#error "cortex-m33 is expected to enable the DSP extension"
#endif

volatile uint32_t in_u32[8];
uint32_t results[640];
uint32_t n_results;

static uint32_t n;
#define PUT(x) (results[n++] = (uint32_t)(x))

// GE as a byte mask (GE[i] set -> byte i = 0xFF).
#define GE_MASK() __sel(0xFFFFFFFFu, 0u)

#define Q_CLEAR() __set_saturation_occurred(0)
#define Q_READ() ((uint32_t)__saturation_occurred())

#define ASM2(ins, a, b)                                                         \
    ({                                                                          \
        uint32_t r_;                                                            \
        __asm__ volatile(ins " %0, %1, %2" : "=r"(r_) : "r"(a), "r"(b));        \
        r_;                                                                     \
    })
#define ASM3(ins, a, b, c)                                                      \
    ({                                                                          \
        uint32_t r_;                                                            \
        __asm__ volatile(ins " %0, %1, %2, %3" : "=r"(r_) : "r"(a), "r"(b),     \
                         "r"(c));                                               \
        r_;                                                                     \
    })
// Clear Q, run `ins r, a, b[, c]`, PUT(result) and PUT(Q).
#define ASMQ2(ins, a, b)                                                        \
    do {                                                                        \
        uint32_t r_, f_;                                                        \
        __asm__ volatile("msr APSR_nzcvq, %4\n\t" ins " %0, %2, %3\n\t"          \
                         "mrs %1, APSR"                                         \
                         : "=&r"(r_), "=&r"(f_)                                 \
                         : "r"(a), "r"(b), "r"(0u)                              \
                         : "cc");                                               \
        PUT(r_);                                                                \
        PUT((f_ >> 27) & 1);                                                    \
    } while (0)

#define PAR(fn)                                                                 \
    PUT(fn(a, b))
#define PAR_GE(fn)                                                              \
    do {                                                                        \
        PUT(fn(a, b));                                                          \
        PUT(GE_MASK());                                                         \
    } while (0)
#define QOP(expr)                                                               \
    do {                                                                        \
        Q_CLEAR();                                                              \
        PUT(expr);                                                              \
        PUT(Q_READ());                                                          \
    } while (0)

__attribute__((noinline)) static void one(uint32_t a, uint32_t b, uint32_t c) {
    // Parallel add/subtract, in dsp_ref::PARALLEL_MNEMONICS order.
    PAR_GE(__sadd16); PAR_GE(__sasx); PAR_GE(__ssax);
    PAR_GE(__ssub16); PAR_GE(__sadd8); PAR_GE(__ssub8);
    PAR(__qadd16); PAR(__qasx); PAR(__qsax); PAR(__qsub16); PAR(__qadd8); PAR(__qsub8);
    PAR(__shadd16); PAR(__shasx); PAR(__shsax); PAR(__shsub16); PAR(__shadd8); PAR(__shsub8);
    PAR_GE(__uadd16); PAR_GE(__uasx); PAR_GE(__usax);
    PAR_GE(__usub16); PAR_GE(__uadd8); PAR_GE(__usub8);
    PAR(__uqadd16); PAR(__uqasx); PAR(__uqsax); PAR(__uqsub16); PAR(__uqadd8); PAR(__uqsub8);
    PAR(__uhadd16); PAR(__uhasx); PAR(__uhsax); PAR(__uhsub16); PAR(__uhadd8); PAR(__uhsub8);

    // Saturating arithmetic.
    QOP(__qadd((int32_t)a, (int32_t)b));
    QOP(__qsub((int32_t)a, (int32_t)b));
    QOP(__qdbl((int32_t)a));
    ASMQ2("qdadd", a, b);
    ASMQ2("qdsub", a, b);
    QOP(__ssat16((int32_t)a, 8));
    QOP(__usat16((int32_t)a, 7));

    // SAD, extends, packing.
    PUT(__usad8(a, b));
    PUT(__usada8(a, b, c));
    PUT(__sxtb16(a));
    PUT(__sxtab16(a, b));
    PUT(__uxtb16(a));
    PUT(__uxtab16(a, b));
    PUT(({ uint32_t r_; __asm__ volatile("sxtb16 %0, %1, ror #8" : "=r"(r_) : "r"(a)); r_; }));
    PUT(({ uint32_t r_; __asm__ volatile("uxtab16 %0, %1, %2, ror #16" : "=r"(r_) : "r"(a), "r"(b)); r_; }));
    PUT(({ uint32_t r_; __asm__ volatile("pkhbt %0, %1, %2, lsl #7" : "=r"(r_) : "r"(a), "r"(b)); r_; }));
    PUT(({ uint32_t r_; __asm__ volatile("pkhtb %0, %1, %2, asr #13" : "=r"(r_) : "r"(a), "r"(b)); r_; }));
    PUT(({ uint32_t r_; __asm__ volatile("pkhtb %0, %1, %2, asr #32" : "=r"(r_) : "r"(a), "r"(b)); r_; }));
    PUT((a & 0xFFFFu) | (b << 16)); // C idiom (gcc: pkhbt ..., lsl #16)

    // Halfword / word multiplies.
    PUT(ASM2("smulbb", a, b));
    PUT(ASM2("smulbt", a, b));
    PUT(ASM2("smultb", a, b));
    PUT(ASM2("smultt", a, b));
    QOP(__smlabb((int32_t)a, (int32_t)b, (int32_t)c));
    QOP(__smlabt((int32_t)a, (int32_t)b, (int32_t)c));
    QOP(__smlatb((int32_t)a, (int32_t)b, (int32_t)c));
    QOP(__smlatt((int32_t)a, (int32_t)b, (int32_t)c));
    PUT(ASM2("smulwb", a, b));
    PUT(ASM2("smulwt", a, b));
    QOP(__smlawb((int32_t)a, (int32_t)b, (int32_t)c));
    QOP(__smlawt((int32_t)a, (int32_t)b, (int32_t)c));
    {
        uint32_t lo = c, hi = a;
        __asm__ volatile("smlalbb %0, %1, %2, %3" : "+r"(lo), "+r"(hi) : "r"(a), "r"(b));
        PUT(lo);
        PUT(hi);
        lo = c;
        hi = b;
        __asm__ volatile("smlaltt %0, %1, %2, %3" : "+r"(lo), "+r"(hi) : "r"(a), "r"(b));
        PUT(lo);
        PUT(hi);
    }

    // Dual multiplies.
    QOP(__smuad((int16x2_t)a, (int16x2_t)b));
    QOP(__smuadx((int16x2_t)a, (int16x2_t)b));
    PUT(__smusd((int16x2_t)a, (int16x2_t)b));
    PUT(__smusdx((int16x2_t)a, (int16x2_t)b));
    QOP(__smlad((int16x2_t)a, (int16x2_t)b, (int32_t)c));
    QOP(__smladx((int16x2_t)a, (int16x2_t)b, (int32_t)c));
    QOP(__smlsd((int16x2_t)a, (int16x2_t)b, (int32_t)c));
    QOP(__smlsdx((int16x2_t)a, (int16x2_t)b, (int32_t)c));
    {
        int64_t acc = (int64_t)(((uint64_t)a << 32) | c);
        uint64_t r;
        r = (uint64_t)__smlald((int16x2_t)a, (int16x2_t)b, acc);
        PUT(r);
        PUT(r >> 32);
        r = (uint64_t)__smlaldx((int16x2_t)a, (int16x2_t)b, acc);
        PUT(r);
        PUT(r >> 32);
        r = (uint64_t)__smlsld((int16x2_t)a, (int16x2_t)b, acc);
        PUT(r);
        PUT(r >> 32);
        r = (uint64_t)__smlsldx((int16x2_t)a, (int16x2_t)b, acc);
        PUT(r);
        PUT(r >> 32);
    }

    // Most-significant-word multiplies.
    PUT(ASM2("smmul", a, b));
    PUT(ASM2("smmulr", a, b));
    PUT(ASM3("smmla", a, b, c));
    PUT(ASM3("smmlar", a, b, c));
    PUT(ASM3("smmls", a, b, c));
    PUT(ASM3("smmlsr", a, b, c));
    PUT((uint32_t)(((int64_t)(int32_t)a * (int32_t)b) >> 32)); // C idiom (gcc: smmul)
}

void run_all(void) {
    n = 0;
    for (uint32_t k = 0; k < 4; k++) {
        one(in_u32[k], in_u32[(k + 3) & 7], in_u32[(k + 5) & 7]);
    }
    // MSR APSR_g writes GE from Rn[19:16]; SEL then reflects it.
    for (uint32_t k = 0; k < 2; k++) {
        uint32_t r_;
        __asm__ volatile("msr APSR_g, %1\n\tsel %0, %2, %3"
                         : "=&r"(r_)
                         : "r"(in_u32[k] << (4 * k)), "r"(0xFFFFFFFFu), "r"(0u)
                         : "cc");
        PUT(r_);
    }
    n_results = n;
}

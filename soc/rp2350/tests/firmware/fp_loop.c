// FP-heavy CPU workload (hard-float FPv5-SP): VLDR/VSTR, VMLA/VFMA,
// VMUL/VADD/VDIV, VCMP + VMRS, VCVT and VMOV in a steady loop.
// Built with essiun_testkit::firmware::build_m33_c_hardfp; the startup
// enables CP10/CP11 before calling reset_main.

#define N 32
static float a[N];
static float b[N];
volatile float result;
volatile int iresult;

__attribute__((noinline)) static float dot(const float *x, const float *y, int n) {
    float s = 0.0f;
    for (int i = 0; i < n; i++) s += x[i] * y[i];
    return s;
}

__attribute__((noinline)) static void scale(float *x, float k, int n) {
    for (int i = 0; i < n; i++) {
        float v = x[i] * k + 0.25f;
        x[i] = v > 4.0f ? v - 3.5f : v;
    }
}

void reset_main(void) {
    for (int i = 0; i < N; i++) {
        a[i] = (float)i * 0.125f;
        b[i] = 1.0f - (float)i / 64.0f;
    }
    for (;;) {
        float d = dot(a, b, N);
        scale(a, 0.75f, N);
        scale(b, 1.0f + d / 1024.0f, N);
        result = d;
        iresult = (int)(d * 16.0f);
    }
}

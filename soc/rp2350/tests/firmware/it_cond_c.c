// IT-block conditional data processing as GCC -O2 emits it for Cortex-M33.
// Paired with it_cond_c_startup.s; see firmware_e2e.rs
// (`it_block_16bit_ops_do_not_set_flags_from_c_at_o2`).
//
// Inside an IT block the 16-bit ADDS/SUBS/NEGS/EORS/... encodings are the
// non-flag-setting forms (ARMv8-M `setflags = !InITBlock()`), so GCC
// freely puts them in the "then" arm of an ITE with the "else" arm still
// conditional on the original compare. E.g. sel_inc compiles to
//     cmp r0, r1 ; ite eq ; addeq r0, r2, #1 ; movne r0, #0
// and count_eq's loop body to
//     cmp r0, r2 ; ite eq ; addeq r4, #1 ; addne.w ip, ip, #2
// An emulator that sets flags for addeq would run both arms.
//
// noipa keeps GCC from constant-propagating the call sites below.

#define NOIPA __attribute__((noipa))

NOIPA int sel_inc(int a, int b, int x) { return a == b ? x + 1 : 0; }

NOIPA int clamp_neg(int v, int k) { return v < 0 ? -v : (v ^ k); }

NOIPA unsigned sel_sub(unsigned a, unsigned b, unsigned x) {
    return a < b ? (x - 3) : (x & 0xF0);
}

NOIPA int count_eq(const int *p, const int *q, int n) {
    int c = 0, d = 0;
    for (int i = 0; i < n; i++) {
        if (p[i] == q[i])
            c++;
        else
            d += 2;
    }
    return c * 100 + d;
}

static const int P[6] = {1, 2, 3, 4, 5, 6};
static const int Q[6] = {1, 0, 3, 4, 0, 6};

// Each check contributes one bit; the Rust test expects all of them.
NOIPA unsigned it_cond_main(void) {
    unsigned ok = 0;
    if (sel_inc(5, 5, 41) == 42) ok |= 1u << 0;
    if (sel_inc(5, 6, 41) == 0) ok |= 1u << 1;
    if (clamp_neg(-7, 0x10) == 7) ok |= 1u << 2;
    if (clamp_neg(7, 0x10) == 0x17) ok |= 1u << 3;
    if (sel_sub(1, 2, 0x13) == 0x10) ok |= 1u << 4;
    if (sel_sub(2, 1, 0x13) == 0x10) ok |= 1u << 5;
    if (count_eq(P, Q, 6) == 404) ok |= 1u << 6;
    return ok;
}

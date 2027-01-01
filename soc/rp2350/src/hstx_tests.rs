//! Unit tests for [`super::Hstx`] (datasheet §12.11).
//!
//! Every datasheet example is pinned as an exact per-cycle (P, N) sequence
//! observed through the opt-in sample trace. Expected sequences are derived
//! from the datasheet prose ("the bit indices presented to the pin are
//! 0, 4, 8, …") with an independent bit-extraction helper, plus a literal
//! spot-check per family so the helper is not the only oracle.

use super::*;

const CSR: u32 = 0x00;
const EXPAND_SHIFT: u32 = 0x24;
const EXPAND_TMDS: u32 = 0x28;
const FIFO_STAT: u32 = 0x0;
const FIFO_FIFO: u32 = 0x4;

const fn bit_reg(i: u32) -> u32 {
    0x04 + 4 * i
}

/// Build a CSR value. `n_shifts` / `clkdiv` take the raw register encoding
/// (0 means 32 / 16 respectively).
fn csr(en: bool, expand: bool, shift: u32, n_shifts: u32, clkdiv: u32, clkphase: u32) -> u32 {
    (en as u32)
        | ((expand as u32) << 1)
        | ((shift & 0x1f) << 8)
        | ((n_shifts & 0x1f) << 16)
        | ((clkphase & 0xf) << 24)
        | ((clkdiv & 0xf) << 28)
}

fn bitcfg(sel_p: u32, sel_n: u32, inv: bool, clk: bool) -> u32 {
    (sel_p & 0x1f) | ((sel_n & 0x1f) << 8) | ((inv as u32) << 16) | ((clk as u32) << 17)
}

fn wr(h: &mut Hstx, off: u32, v: u32) {
    h.write_ctrl(off, v, WriteKind::Normal);
}

/// Traced HSTX with the trace buffer enabled.
fn traced() -> Hstx {
    let mut h = Hstx::new();
    h.enable_trace(4096);
    h
}

/// Run `cycles` HSTX cycles, returning every recorded sample.
fn run(h: &mut Hstx, start: u64, cycles: u64) -> Vec<HstxSample> {
    for t in start..start + cycles {
        h.step_cycle(Tick(t), 0);
    }
    h.take_trace()
}

/// (P, N) of output bit `pin` on every *shifted* sample.
fn pin_seq(samples: &[HstxSample], pin: u32) -> Vec<(u8, u8)> {
    samples
        .iter()
        .filter(|s| s.shifted)
        .map(|s| ((s.p >> pin) & 1, (s.n >> pin) & 1))
        .collect()
}

fn bit(w: u32, i: u32) -> u8 {
    ((w >> (i % 32)) & 1) as u8
}

const W0: u32 = 0x9E37_79B9;
const W1: u32 = 0x0F1E_2D3C;

// ---------------------------------------------------------------------------
// Control registers: reset values / masks / retention
// ---------------------------------------------------------------------------

#[test]
fn ctrl_reset_values_match_datasheet() {
    let h = Hstx::new();
    assert_eq!(h.read_ctrl(CSR), 0x1005_0600, "CSR reset");
    for i in 0..8 {
        assert_eq!(h.read_ctrl(bit_reg(i)), 0, "BIT{i} reset");
    }
    assert_eq!(h.read_ctrl(EXPAND_SHIFT), 0x0100_0100, "EXPAND_SHIFT reset");
    assert_eq!(h.read_ctrl(EXPAND_TMDS), 0, "EXPAND_TMDS reset");
    // Unmapped offsets read 0.
    assert_eq!(h.read_ctrl(0x2c), 0);
    assert_eq!(h.read_ctrl(0xffc), 0);
}

#[test]
fn ctrl_write_masks_reserved_bits_and_retains_all_fields() {
    let mut h = Hstx::new();
    // EN=0 in the all-ones pattern would be 1; keep EN low so the
    // datapath stays idle — mask check only. 0xffff_fffe → CSR mask w/o EN.
    wr(&mut h, CSR, 0xffff_fffe);
    assert_eq!(
        h.read_ctrl(CSR),
        0xff1f_1f72,
        "CSR mask 0xff1f1f73 minus EN"
    );
    wr(&mut h, CSR, 0xffff_ffff);
    assert_eq!(h.read_ctrl(CSR), 0xff1f_1f73, "CSR mask");
    for i in 0..8 {
        wr(&mut h, bit_reg(i), 0xffff_ffff);
        assert_eq!(h.read_ctrl(bit_reg(i)), 0x0003_1f1f, "BIT{i} mask");
    }
    wr(&mut h, EXPAND_SHIFT, 0xffff_ffff);
    assert_eq!(h.read_ctrl(EXPAND_SHIFT), 0x1f1f_1f1f, "EXPAND_SHIFT mask");
    wr(&mut h, EXPAND_TMDS, 0xffff_ffff);
    assert_eq!(h.read_ctrl(EXPAND_TMDS), 0x00ff_ffff, "EXPAND_TMDS mask");

    // COUPLED_MODE / COUPLED_SEL are plain R/W (behaviour not modelled).
    wr(&mut h, CSR, (1 << 4) | (2 << 5));
    assert_eq!(h.read_ctrl(CSR), (1 << 4) | (2 << 5));
    // EXPAND_TMDS arbitrary pattern retained exactly.
    wr(&mut h, EXPAND_TMDS, 0x00a5_5a3c);
    assert_eq!(h.read_ctrl(EXPAND_TMDS), 0x00a5_5a3c);
    // Writes to unmapped offsets are absorbed.
    wr(&mut h, 0x2c, 0xdead_beef);
    assert_eq!(h.read_ctrl(0x2c), 0);
}

#[test]
fn ctrl_atomic_alias_writes_apply_rmw() {
    let mut h = Hstx::new();
    h.write_ctrl(bit_reg(3), 0x0000_0005, WriteKind::Normal);
    h.write_ctrl(bit_reg(3), 0x0001_0000, WriteKind::Set);
    assert_eq!(h.read_ctrl(bit_reg(3)), 0x0001_0005);
    h.write_ctrl(bit_reg(3), 0x0000_0004, WriteKind::Clr);
    assert_eq!(h.read_ctrl(bit_reg(3)), 0x0001_0001);
    h.write_ctrl(bit_reg(3), 0x0003_0000, WriteKind::Xor);
    assert_eq!(h.read_ctrl(bit_reg(3)), 0x0002_0001);
    // SET alias must still honour the register mask.
    h.write_ctrl(EXPAND_TMDS, 0xff00_0000, WriteKind::Set);
    assert_eq!(h.read_ctrl(EXPAND_TMDS), 0);
}

// ---------------------------------------------------------------------------
// FIFO block
// ---------------------------------------------------------------------------

#[test]
fn fifo_stat_reset_is_empty() {
    let h = Hstx::new();
    // LEVEL 0, FULL 0, EMPTY 1, WOF 0.
    assert_eq!(h.read_fifo(FIFO_STAT), 1 << 9);
    assert_eq!(h.fifo_level(), 0);
    assert!(!h.fifo_full());
}

#[test]
fn fifo_stat_tracks_level_full_empty() {
    let mut h = Hstx::new();
    for n in 1..=8u32 {
        h.write_fifo(FIFO_FIFO, n, WriteKind::Normal);
        let full = (n == 8) as u32;
        assert_eq!(h.read_fifo(FIFO_STAT), n | (full << 8), "after {n} pushes");
    }
    assert!(h.fifo_full());
}

#[test]
fn fifo_write_when_full_discards_and_sets_sticky_wof_cleared_by_w1c() {
    let mut h = traced();
    for n in 0..8u32 {
        h.push_fifo(0x100 + n);
    }
    h.write_fifo(FIFO_FIFO, 0xdead_beef, WriteKind::Normal);
    assert_eq!(h.read_fifo(FIFO_STAT), 8 | (1 << 8) | (1 << 10));

    // Writing 0 to WOF does not clear it; writing to other bits is ignored.
    h.write_fifo(FIFO_STAT, 0x3ff, WriteKind::Normal);
    assert_ne!(h.read_fifo(FIFO_STAT) & (1 << 10), 0, "WOF is sticky");
    // CLR / XOR aliases do not clear WOF (documented choice).
    h.write_fifo(FIFO_STAT, 1 << 10, WriteKind::Clr);
    h.write_fifo(FIFO_STAT, 1 << 10, WriteKind::Xor);
    assert_ne!(h.read_fifo(FIFO_STAT) & (1 << 10), 0);
    // W1C.
    h.write_fifo(FIFO_STAT, 1 << 10, WriteKind::Normal);
    assert_eq!(h.read_fifo(FIFO_STAT), 8 | (1 << 8));
    // SET alias with bit 10 also clears (write-one strobe).
    h.write_fifo(FIFO_FIFO, 1, WriteKind::Normal);
    h.write_fifo(FIFO_STAT, 1 << 10, WriteKind::Set);
    assert_eq!(h.read_fifo(FIFO_STAT) & (1 << 10), 0);

    // The discarded word never appears: drain via LSB-first 32-bit shifts
    // using all 8 pins as byte lanes (N_SHIFTS=1, SHIFT=0 → one word/cycle).
    for i in 0..8 {
        wr(&mut h, bit_reg(i), bitcfg(i, i + 8, false, false));
    }
    wr(&mut h, CSR, csr(true, false, 0, 1, 1, 0));
    let s = run(&mut h, 0, 10);
    let lows: Vec<u8> = s.iter().filter(|s| s.shifted).map(|s| s.p).collect();
    assert_eq!(lows, (0..8u8).collect::<Vec<_>>(), "0x100..0x107 low bytes");
    assert_eq!(h.fifo_level(), 0);
}

#[test]
fn wof_survives_the_hstx_draining_the_fifo() {
    let mut h = Hstx::new();
    for n in 0..9u32 {
        h.push_fifo(n); // 9th write overflows
    }
    assert_ne!(h.read_fifo(FIFO_STAT) & (1 << 10), 0);
    wr(&mut h, bit_reg(0), bitcfg(0, 0, false, false));
    wr(&mut h, CSR, csr(true, false, 0, 1, 1, 0));
    for t in 0..3 {
        assert!(h.step_cycle(Tick(t), 0));
    }
    assert_eq!(h.fifo_level(), 5);
    assert_eq!(
        h.read_fifo(FIFO_STAT),
        5 | (1 << 10),
        "draining does not clear WOF"
    );
    h.write_fifo(FIFO_STAT, 1 << 10, WriteKind::Normal);
    assert_eq!(h.read_fifo(FIFO_STAT), 5);
}

#[test]
fn fifo_register_reads_zero_without_side_effect() {
    let mut h = Hstx::new();
    h.push_fifo(0x1234_5678);
    assert_eq!(h.read_fifo(FIFO_FIFO), 0);
    assert_eq!(h.fifo_level(), 1, "read must not pop");
    // Unmapped offsets inside the block read 0 / absorb writes.
    assert_eq!(h.read_fifo(0x8), 0);
    h.write_fifo(0x8, 0xffff_ffff, WriteKind::Normal);
    assert_eq!(h.fifo_level(), 1);
}

#[test]
fn fifo_data_write_ignores_alias_kind() {
    let mut h = Hstx::new();
    h.write_fifo(FIFO_FIFO, 0x55, WriteKind::Set);
    h.write_fifo(FIFO_FIFO, 0x66, WriteKind::Clr);
    assert_eq!(h.fifo_level(), 2, "each alias write is one push");
}

#[test]
fn dreq_is_not_full_independent_of_enable() {
    let mut h = Hstx::new();
    assert!(
        h.dreq(),
        "empty FIFO, EN=0: DREQ asserted (prefill allowed)"
    );
    for n in 0..7 {
        h.push_fifo(n);
        assert!(h.dreq());
    }
    h.push_fifo(7);
    assert!(!h.dreq(), "full → DREQ low");
    // Enabling (and draining one word) re-asserts it.
    wr(&mut h, CSR, csr(true, false, 1, 1, 1, 0));
    h.step_cycle(Tick(0), 0);
    assert!(h.dreq());
}

#[test]
fn fifo_is_not_popped_while_disabled_and_survives_en_low() {
    let mut h = Hstx::new();
    h.push_fifo(1);
    h.push_fifo(2);
    assert!(!h.is_active(), "EN=0 → idle");
    assert!(!h.step_cycle(Tick(0), 0));
    assert_eq!(h.fifo_level(), 2);
    wr(&mut h, CSR, csr(true, false, 0, 4, 1, 0));
    h.step_cycle(Tick(1), 0); // pops word 1 into the shifter
    assert_eq!(h.fifo_level(), 1);
    wr(&mut h, CSR, csr(false, false, 0, 4, 1, 0));
    assert_eq!(h.fifo_level(), 1, "EN low keeps FIFO contents");
}

// ---------------------------------------------------------------------------
// Output shift register + bit crossbar: datasheet single-pin examples
// ---------------------------------------------------------------------------

fn single_pin(n_shifts: u32, shift: u32, sel_p: u32, sel_n: u32, words: &[u32]) -> Vec<(u8, u8)> {
    let mut h = traced();
    for &w in words {
        h.push_fifo(w);
    }
    wr(&mut h, bit_reg(0), bitcfg(sel_p, sel_n, false, false));
    wr(&mut h, CSR, csr(true, false, shift, n_shifts, 1, 0));
    let s = run(&mut h, 0, 200);
    pin_seq(&s, 0)
}

#[test]
fn example_lsb_first_one_bit_per_cycle() {
    let seq = single_pin(0 /* =32 */, 1, 0, 0, &[W0]);
    let want: Vec<_> = (0..32).map(|k| (bit(W0, k), bit(W0, k))).collect();
    assert_eq!(seq, want);
    // Literal spot check: W0 = 0x9E3779B9 → LSBs 1,0,0,1,1,1,0,1.
    let p: Vec<u8> = seq[..8].iter().map(|x| x.0).collect();
    assert_eq!(p, [1, 0, 0, 1, 1, 1, 0, 1]);
}

#[test]
fn example_n_shifts_32_explicit_equals_zero_encoding() {
    // N_SHIFTS is 5 bits; 32 is not encodable, 0 means 32 — pin that
    // each of two words occupies exactly 32 cycles.
    let seq = single_pin(0, 1, 0, 0, &[W0, W1]);
    assert_eq!(seq.len(), 64);
    let want: Vec<_> = (0..32)
        .map(|k| (bit(W0, k), bit(W0, k)))
        .chain((0..32).map(|k| (bit(W1, k), bit(W1, k))))
        .collect();
    assert_eq!(seq, want);
}

#[test]
fn example_msb_first_one_bit_per_cycle() {
    let seq = single_pin(0, 31, 31, 31, &[W0]);
    let want: Vec<_> = (0..32)
        .map(|k| (bit(W0, 31 - k), bit(W0, 31 - k)))
        .collect();
    assert_eq!(seq, want);
    // 0x9E… → MSBs 1,0,0,1,1,1,1,0.
    let p: Vec<u8> = seq[..8].iter().map(|x| x.0).collect();
    assert_eq!(p, [1, 0, 0, 1, 1, 1, 1, 0]);
}

#[test]
fn example_lsb_first_ddr_two_bits_per_cycle() {
    let seq = single_pin(16, 2, 0, 1, &[W0]);
    let want: Vec<_> = (0..16)
        .map(|k| (bit(W0, 2 * k), bit(W0, 2 * k + 1)))
        .collect();
    assert_eq!(seq, want);
    // 0x…B9 = 1011_1001: pairs (1,0) (0,1) (1,1) (0,1).
    assert_eq!(&seq[..4], &[(1, 0), (0, 1), (1, 1), (0, 1)]);
}

#[test]
fn example_msb_first_ddr_two_bits_per_cycle() {
    let seq = single_pin(16, 30, 31, 30, &[W0]);
    let want: Vec<_> = (0..16)
        .map(|k| (bit(W0, 31 - 2 * k), bit(W0, 30 - 2 * k)))
        .collect();
    assert_eq!(seq, want);
    // 0x9E = 1001_1110: pairs (1,0) (0,1) (1,1) (1,0).
    assert_eq!(&seq[..4], &[(1, 0), (0, 1), (1, 1), (1, 0)]);
}

#[test]
fn example_every_fourth_bit_over_eight_cycles() {
    let seq = single_pin(8, 4, 0, 0, &[W0, W1]);
    // "The bit indices presented to the pin are 0, 4, 8, …, 28."
    let idx = [0, 4, 8, 12, 16, 20, 24, 28];
    let want: Vec<_> = idx
        .iter()
        .map(|&i| (bit(W0, i), bit(W0, i)))
        .chain(idx.iter().map(|&i| (bit(W1, i), bit(W1, i))))
        .collect();
    assert_eq!(seq, want, "8 cycles per word, then refill");
}

#[test]
fn example_n_shifts_32_shift_4_repeats_pattern_four_times() {
    let seq = single_pin(0, 4, 0, 0, &[W0, W1]);
    assert_eq!(seq.len(), 64);
    let pat0: Vec<_> = (0..8).map(|k| (bit(W0, 4 * k), bit(W0, 4 * k))).collect();
    let pat1: Vec<_> = (0..8).map(|k| (bit(W1, 4 * k), bit(W1, 4 * k))).collect();
    for r in 0..4 {
        assert_eq!(&seq[r * 8..r * 8 + 8], &pat0[..], "W0 repeat {r}");
        assert_eq!(&seq[32 + r * 8..32 + r * 8 + 8], &pat1[..], "W1 repeat {r}");
    }
}

// ---------------------------------------------------------------------------
// Multi-pin examples
// ---------------------------------------------------------------------------

#[test]
fn example_multi_pin_zipped_bit_pairs() {
    let mut h = traced();
    h.push_fifo(W0);
    wr(&mut h, bit_reg(0), bitcfg(0, 2, false, false));
    wr(&mut h, bit_reg(1), bitcfg(1, 3, false, false));
    wr(&mut h, CSR, csr(true, false, 4, 8, 1, 0));
    let s = run(&mut h, 0, 20);
    let b0 = pin_seq(&s, 0);
    let b1 = pin_seq(&s, 1);
    assert_eq!(b0.len(), 8);
    for k in 0..8 {
        assert_eq!(b0[k], (bit(W0, 4 * k as u32), bit(W0, 4 * k as u32 + 2)));
        assert_eq!(
            b1[k],
            (bit(W0, 4 * k as u32 + 1), bit(W0, 4 * k as u32 + 3))
        );
    }
    // Consecutive bit-pairs of the word appear in order: (BIT0,BIT1) in P
    // then N is bit-pair 2k then 2k+1.
    let pairs: Vec<u8> = (0..8)
        .flat_map(|k| [b0[k].0 | (b1[k].0 << 1), b0[k].1 | (b1[k].1 << 1)])
        .collect();
    let want: Vec<u8> = (0..16).map(|j| ((W0 >> (2 * j)) & 3) as u8).collect();
    assert_eq!(pairs, want);
}

#[test]
fn example_multi_pin_unzipped_16_bit_halves() {
    let mut h = traced();
    h.push_fifo(W0);
    wr(&mut h, bit_reg(0), bitcfg(0, 1, false, false));
    wr(&mut h, bit_reg(1), bitcfg(16, 17, false, false));
    wr(&mut h, CSR, csr(true, false, 2, 8, 1, 0));
    let s = run(&mut h, 0, 20);
    let b0 = pin_seq(&s, 0);
    let b1 = pin_seq(&s, 1);
    assert_eq!(b0.len(), 8);
    for k in 0..8u32 {
        assert_eq!(
            b0[k as usize],
            (bit(W0, 2 * k), bit(W0, 2 * k + 1)),
            "lo half"
        );
        assert_eq!(
            b1[k as usize],
            (bit(W0, 16 + 2 * k), bit(W0, 17 + 2 * k)),
            "hi half"
        );
    }
}

// ---------------------------------------------------------------------------
// Refill / underflow
// ---------------------------------------------------------------------------

#[test]
fn refill_has_no_bubble_when_data_available() {
    let mut h = traced();
    for w in [0x0000_0011, 0x0000_0022, 0x0000_0033] {
        h.push_fifo(w);
    }
    for i in 0..8 {
        wr(&mut h, bit_reg(i), bitcfg(i, i, false, false));
    }
    // N_SHIFTS=2, SHIFT=16: each word gives 2 cycles (low byte, then the
    // low byte of the upper half which is 0).
    wr(&mut h, CSR, csr(true, false, 16, 2, 1, 0));
    let s = run(&mut h, 100, 6);
    assert_eq!(s.len(), 6);
    let ticks: Vec<u64> = s.iter().map(|x| x.tick.0).collect();
    assert_eq!(ticks, (100..106).collect::<Vec<_>>());
    assert!(s.iter().all(|x| x.shifted), "no bubble on refill");
    let p: Vec<u8> = s.iter().map(|x| x.p).collect();
    assert_eq!(p, [0x11, 0, 0x22, 0, 0x33, 0]);
}

#[test]
fn underflow_holds_pads_and_stops_clock_then_resumes() {
    let mut h = traced();
    h.push_fifo(0x0000_0001);
    wr(&mut h, bit_reg(0), bitcfg(0, 0, false, false));
    wr(&mut h, bit_reg(1), bitcfg(0, 0, false, true)); // clock
    // N_SHIFTS=1, SHIFT=1, CLKDIV=2 (clock period = 2 shifted cycles).
    wr(&mut h, CSR, csr(true, false, 1, 1, 2, 0));
    assert!(h.is_active());
    let s = run(&mut h, 0, 1);
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].p & 3, s[0].n & 3), (0b01, 0b01), "data 1, clock low");
    // FIFO empty, shifter empty → idle; stepping does nothing, pads hold.
    assert!(!h.is_active());
    for t in 1..10 {
        assert!(!h.step_cycle(Tick(t), 0), "no work while underflowed");
    }
    assert!(h.take_trace().is_empty(), "stall cycles are not recorded");
    assert_eq!((h.pad_p() & 3, h.pad_n() & 3), (0b01, 0b01), "pads hold");

    // New data: clock resumes from where it stopped (second half → high).
    h.push_fifo(0);
    assert!(h.is_active());
    let s = run(&mut h, 10, 1);
    assert_eq!((s[0].p & 3, s[0].n & 3), (0b10, 0b10), "data 0, clock high");
}

#[test]
fn en_low_flushes_shifter_but_keeps_fifo() {
    let mut h = traced();
    h.push_fifo(0x0000_00ff);
    h.push_fifo(0x0000_0055);
    for i in 0..8 {
        wr(&mut h, bit_reg(i), bitcfg(i, i, false, false));
    }
    // N_SHIFTS=4, SHIFT=0 → each word held for 4 cycles.
    wr(&mut h, CSR, csr(true, false, 0, 4, 1, 0));
    let s = run(&mut h, 0, 2);
    assert_eq!(s.iter().map(|x| x.p).collect::<Vec<_>>(), [0xff, 0xff]);
    wr(&mut h, CSR, csr(false, false, 0, 4, 1, 0));
    assert!(!h.is_active());
    assert_eq!(h.fifo_level(), 1);
    wr(&mut h, CSR, csr(true, false, 0, 4, 1, 0));
    let s = run(&mut h, 2, 5);
    // The flushed 0xff word is gone; the next word runs a full 4 cycles.
    assert_eq!(s.iter().map(|x| x.p).collect::<Vec<_>>(), [0x55; 4]);
}

#[test]
fn en_low_holds_data_pads_but_returns_clock_to_initial_phase() {
    let mut h = traced();
    h.push_fifo(0x0000_00a5);
    for i in 0..7 {
        wr(&mut h, bit_reg(i), bitcfg(i, i, false, false));
    }
    wr(&mut h, bit_reg(7), bitcfg(0, 0, false, true)); // CLK on pin 7
    // CLKDIV=1, CLKPHASE=0: clock P low, N high on the first cycle.
    wr(&mut h, CSR, csr(true, false, 0, 4, 1, 0));
    run(&mut h, 0, 1);
    assert_eq!((h.pad_p(), h.pad_n()), (0x25, 0xa5));
    wr(&mut h, CSR, csr(false, false, 0, 4, 1, 0));
    // Data pins 0..6 hold their last driven value; the clock pin returns
    // to the level of the initial phase (low).
    assert_eq!((h.pad_p(), h.pad_n()), (0x25, 0x25));
}

// ---------------------------------------------------------------------------
// Clock generator
// ---------------------------------------------------------------------------

/// Clock waveform (P, N) on BIT0 (CLK=1) for `cycles` shifted cycles.
fn clock_wave(clkdiv: u32, clkphase: u32, cycles: usize) -> Vec<(u8, u8)> {
    let mut h = traced();
    wr(&mut h, bit_reg(0), bitcfg(0, 0, false, true));
    wr(&mut h, bit_reg(1), bitcfg(0, 0, true, true)); // antiphase clock
    for _ in 0..4 {
        h.push_fifo(0);
    }
    // N_SHIFTS=32 SHIFT=1 → 32 shifted cycles per word.
    wr(&mut h, CSR, csr(true, false, 1, 0, clkdiv, clkphase));
    let s = run(&mut h, 0, cycles as u64);
    let c0 = pin_seq(&s, 0);
    let c1 = pin_seq(&s, 1);
    for (a, b) in c0.iter().zip(&c1) {
        assert_eq!((a.0 ^ 1, a.1 ^ 1), *b, "INV gives an antiphase clock");
    }
    c0
}

#[test]
fn clock_clkdiv_zero_means_sixteen() {
    let w = clock_wave(0, 0, 48);
    let mut want = vec![(0, 0); 8];
    want.extend(vec![(1, 1); 8]);
    let want: Vec<_> = want.iter().cycle().take(48).copied().collect();
    assert_eq!(w, want);
}

#[test]
fn clock_even_period() {
    assert_eq!(
        clock_wave(2, 0, 6),
        [(0, 0), (1, 1), (0, 0), (1, 1), (0, 0), (1, 1)]
    );
    assert_eq!(clock_wave(1, 0, 3), [(0, 1), (0, 1), (0, 1)], "CLKDIV=1");
}

#[test]
fn clock_odd_period_transitions_mid_cycle() {
    // CLKDIV=5 → 10 half-cycles: low 5 halves, high 5 halves.
    let w = clock_wave(5, 0, 10);
    let period = [(0, 0), (0, 0), (0, 1), (1, 1), (1, 1)];
    assert_eq!(&w[..5], &period);
    assert_eq!(&w[5..], &period);
}

#[test]
fn clock_phase_ddr_centre_aligned_example() {
    // CLKDIV=2, CLKPHASE=1 (CSR.CLKPHASE register description + §12.11.4.1
    // DDR example): initially low, first rising edge 0.5 cycles after the
    // first data, first falling edge 1.5 cycles after.
    let w = clock_wave(2, 1, 4);
    assert_eq!(w, [(0, 1), (1, 0), (0, 1), (1, 0)]);
}

#[test]
fn clock_phase_sdr_examples_are_mutual_inverses() {
    // §12.11.4.1 SDR settings. Under the CSR.CLKPHASE register semantics
    // (phase in half-cycles, low for the first half of the period) CLKDIV=1
    // CLKPHASE=1 gives high-then-low each cycle, and CLKPHASE=2 (outside
    // the documented `< 2*CLKDIV` range; reduced modulo the period) gives
    // low-then-high. The datasheet states the falling-edge setting is
    // equivalent to the rising-edge setting with the clock inverted — which
    // is exactly what we pin. See the module docs for the edge-alignment
    // discrepancy.
    let rising = clock_wave(1, 1, 4);
    let falling = clock_wave(1, 2, 4);
    assert_eq!(rising, [(1, 0); 4]);
    assert_eq!(falling, [(0, 1); 4]);
    assert_eq!(clock_wave(1, 0, 4), falling, "CLKPHASE 2 ≡ 0 mod period");
}

#[test]
fn clock_idle_level_while_disabled_follows_initial_phase() {
    fn idle(clkdiv: u32, clkphase: u32) -> (u8, u8) {
        let mut h = Hstx::new();
        wr(&mut h, bit_reg(0), bitcfg(0, 0, false, true));
        wr(&mut h, CSR, csr(false, false, 1, 0, clkdiv, clkphase));
        (h.pad_p() & 1, h.pad_n() & 1)
    }
    assert_eq!(idle(2, 0), (0, 0), "phase 0 < half period → low");
    assert_eq!(idle(2, 1), (0, 0));
    assert_eq!(idle(2, 2), (1, 1), "phase ≥ half period → high");
    assert_eq!(idle(2, 3), (1, 1));
    assert_eq!(idle(5, 4), (0, 0));
    assert_eq!(idle(5, 5), (1, 1));
    assert_eq!(idle(0, 15), (0, 0), "CLKDIV 0 = 16: half period 16");
    assert_eq!(idle(1, 1), (1, 1));
}

#[test]
fn clock_returns_to_initial_phase_on_en_low() {
    let mut h = traced();
    wr(&mut h, bit_reg(0), bitcfg(0, 0, false, true));
    for _ in 0..2 {
        h.push_fifo(0);
    }
    wr(&mut h, CSR, csr(true, false, 1, 0, 5, 0));
    let first = pin_seq(&run(&mut h, 0, 3), 0);
    assert_eq!(first, [(0, 0), (0, 0), (0, 1)]);
    // Clock is now high (mid-period). Dropping EN restores the initial
    // phase and its idle (low) level immediately.
    wr(&mut h, CSR, csr(false, false, 1, 0, 5, 0));
    assert_eq!(h.pad_p() & 1, 0);
    assert_eq!(h.pad_n() & 1, 0);
    wr(&mut h, CSR, csr(true, false, 1, 0, 5, 0));
    let again = pin_seq(&run(&mut h, 3, 5), 0);
    assert_eq!(again, [(0, 0), (0, 0), (0, 1), (1, 1), (1, 1)]);
}

// ---------------------------------------------------------------------------
// TMDS-style configuration using RAW data (no TMDS encoding)
// ---------------------------------------------------------------------------

#[test]
fn tmds_style_config_serialises_10_bit_symbols_lsb_first_with_differential_pairs() {
    let mut h = traced();
    // Two words, three 10-bit symbols each.
    let syms: [[u32; 3]; 2] = [[0x2AA, 0x155, 0x3E1], [0x0F0, 0x30C, 0x001]];
    for s in &syms {
        h.push_fifo(s[0] | (s[1] << 10) | (s[2] << 20));
    }
    wr(&mut h, bit_reg(0), bitcfg(0, 1, false, false));
    wr(&mut h, bit_reg(1), bitcfg(0, 1, true, false));
    wr(&mut h, bit_reg(2), bitcfg(10, 11, false, false));
    wr(&mut h, bit_reg(3), bitcfg(10, 11, true, false));
    wr(&mut h, bit_reg(4), bitcfg(20, 21, false, false));
    wr(&mut h, bit_reg(5), bitcfg(20, 21, true, false));
    wr(&mut h, bit_reg(6), bitcfg(0, 0, false, true));
    wr(&mut h, bit_reg(7), bitcfg(0, 0, true, true));
    wr(&mut h, CSR, csr(true, false, 2, 5, 5, 0));
    let s = run(&mut h, 0, 12);
    let shifted: Vec<_> = s.iter().filter(|x| x.shifted).collect();
    assert_eq!(shifted.len(), 10, "5 cycles per word, no bubble");
    for (wi, sym) in syms.iter().enumerate() {
        for (lane, &want) in sym.iter().enumerate() {
            // Reassemble the 10-bit symbol LSB-first from 5 (P, N) cycles.
            let mut got = 0u32;
            for k in 0..5 {
                let smp = shifted[wi * 5 + k];
                let p = ((smp.p >> (2 * lane)) & 1) as u32;
                let n = ((smp.n >> (2 * lane)) & 1) as u32;
                got |= p << (2 * k) | n << (2 * k + 1);
                // Differential pair: odd pin is the complement.
                assert_eq!((smp.p >> (2 * lane + 1)) & 1, (smp.p >> (2 * lane) & 1) ^ 1);
                assert_eq!((smp.n >> (2 * lane + 1)) & 1, (smp.n >> (2 * lane) & 1) ^ 1);
            }
            assert_eq!(got, want, "word {wi} lane {lane}");
        }
        // TMDS clock: 5-cycle period aligned to the word refresh.
        let clk: Vec<(u8, u8)> = (0..5)
            .map(|k| {
                let smp = shifted[wi * 5 + k];
                ((smp.p >> 6) & 1, (smp.n >> 6) & 1)
            })
            .collect();
        assert_eq!(clk, [(0, 0), (0, 0), (0, 1), (1, 1), (1, 1)]);
        for k in 0..5 {
            let smp = shifted[wi * 5 + k];
            assert_eq!((smp.p >> 7) & 1, ((smp.p >> 6) & 1) ^ 1);
            assert_eq!((smp.n >> 7) & 1, ((smp.n >> 6) & 1) ^ 1);
        }
    }
}

// ---------------------------------------------------------------------------
// Command expander
// ---------------------------------------------------------------------------

const RAW: u32 = 0x0000;
const RAW_REPEAT: u32 = 0x1000;
const TMDS: u32 = 0x2000;
const NOP: u32 = 0xf000;

/// Expander harness: 8 pins mapped so P = byte0 and N = byte1 of the
/// word presented to the output shifter. N_SHIFTS=`n_shifts`, SHIFT=8.
fn expander(n_shifts: u32, expand_shift: u32, fifo: &[u32]) -> Hstx {
    let mut h = traced();
    for &w in fifo {
        h.push_fifo(w);
    }
    for i in 0..8 {
        wr(&mut h, bit_reg(i), bitcfg(i, i + 8, false, false));
    }
    wr(&mut h, EXPAND_SHIFT, expand_shift);
    wr(&mut h, CSR, csr(true, true, 8, n_shifts, 1, 0));
    h
}

/// Compact sample view: `Some(p)` for a shifted cycle, `None` for a
/// bubble cycle (work done, e.g. a command pop, but nothing shifted).
fn view(s: &[HstxSample]) -> Vec<Option<u8>> {
    s.iter().map(|x| x.shifted.then_some(x.p)).collect()
}

/// EXPAND_SHIFT encoding for the RAW fields.
fn raw_shift(n_shifts: u32, shift: u32) -> u32 {
    0x0100_0000 | ((n_shifts & 0x1f) << 8) | (shift & 0x1f)
}

#[test]
fn expander_starts_in_need_command() {
    let h = expander(1, raw_shift(1, 0), &[]);
    assert_eq!(h.expander_state(), ExpanderState::NeedCommand);
    assert!(!h.is_active(), "nothing to do");
}

#[test]
fn expander_raw_count_1_and_small_n_with_command_bubble() {
    let mut h = expander(
        1,
        raw_shift(1, 0),
        &[RAW | 1, 0xa1, RAW | 3, 0xb1, 0xb2, 0xb3],
    );
    let s = run(&mut h, 0, 12);
    // cmd pop = bubble, then one data word per cycle (N_SHIFTS=1).
    assert_eq!(
        view(&s),
        [None, Some(0xa1), None, Some(0xb1), Some(0xb2), Some(0xb3)]
    );
    assert_eq!(h.fifo_level(), 0);
    assert_eq!(h.expander_state(), ExpanderState::NeedCommand);
    assert!(!h.is_active());
}

#[test]
fn expander_bubble_is_hidden_when_n_shifts_greater_than_one() {
    // N_SHIFTS=2: the next command is popped while the shifter is still
    // busy with the previous word → contiguous output.
    let mut h = expander(2, raw_shift(1, 0), &[RAW | 1, 0x0201, RAW | 1, 0x0403]);
    let s = run(&mut h, 0, 8);
    assert_eq!(
        view(&s),
        [None, Some(0x01), Some(0x02), Some(0x03), Some(0x04)],
        "only the very first command costs a bubble"
    );
}

#[test]
fn expander_raw_n_shifts_and_raw_shift_reuse_each_data_word() {
    // RAW_N_SHIFTS=2, RAW_SHIFT=8: each data word yields 2 outputs (w,
    // w ror 8); count=4 → 2 data words consumed.
    let mut h = expander(1, raw_shift(2, 8), &[RAW | 4, 0x0000_2211, 0x0000_4433]);
    let s = run(&mut h, 0, 8);
    assert_eq!(
        view(&s),
        [None, Some(0x11), Some(0x22), Some(0x33), Some(0x44)]
    );
    assert_eq!(h.fifo_level(), 0);
}

#[test]
fn expander_raw_count_ending_mid_data_word_discards_the_remainder() {
    // RAW_N_SHIFTS=2 but count=1: the second half of the data word is
    // dropped and the next FIFO word is decoded as a command. The command
    // pop is a bubble (same rule as RAW_REPEAT and the expansion-register
    // path, see `expander_every_command_costs_one_bubble_at_n_shifts_1`).
    let mut h = expander(1, raw_shift(2, 8), &[RAW | 1, 0x0000_2211, RAW | 1, 0x55]);
    let s = run(&mut h, 0, 8);
    assert_eq!(view(&s), [None, Some(0x11), None, Some(0x55)]);
}

#[test]
fn expander_raw_infinite_count_streams_every_word_as_data() {
    let data = [0x11, 0xf000, 0x1003, 0x22]; // NOP / RAW_REPEAT lookalikes
    let mut fifo = vec![RAW]; // count 0 = infinite
    fifo.extend(data);
    let mut h = expander(1, raw_shift(1, 0), &fifo);
    let s = run(&mut h, 0, 10);
    assert_eq!(
        view(&s),
        [None, Some(0x11), Some(0x00), Some(0x03), Some(0x22)]
    );
    assert_eq!(h.expander_state(), ExpanderState::Emitting);
    // More data continues the same command.
    h.push_fifo(0x33);
    assert_eq!(view(&run(&mut h, 10, 2)), [Some(0x33)]);
}

#[test]
fn expander_raw_repeat_pops_exactly_one_data_word() {
    // If RAW_REPEAT consumed more than its single data word, the RAW
    // command after it would be misread; 0x88 proves it was not.
    let mut h = expander(1, raw_shift(1, 0), &[RAW_REPEAT | 3, 0x77, RAW | 1, 0x88]);
    let s = run(&mut h, 0, 4);
    assert_eq!(view(&s), [None, Some(0x77), Some(0x77), Some(0x77)]);
    // The last repeat word came from the expansion register (no FIFO
    // pop), but the expander delivered it to the shifter in that cycle, so
    // it could not also pop the next command (§12.11.5).
    assert_eq!(h.fifo_level(), 2, "RAW|1 and 0x88 are left");
    assert_eq!(h.expander_state(), ExpanderState::NeedCommand);
    assert_eq!(
        view(&run(&mut h, 4, 3)),
        [None, Some(0x88)],
        "command pop costs a bubble at N_SHIFTS=1"
    );
    assert_eq!(h.fifo_level(), 0);
}

/// §12.11.5: "the command expander cannot output data on the cycle where
/// it pops a command from the FIFO". With N_SHIFTS=1 the shifter takes a
/// word from the expander on every cycle, so each command costs exactly
/// one bubble regardless of where the command's last word came from (a
/// FIFO data pop, the RAW expansion register, or RAW_REPEAT recirculation).
#[test]
fn expander_every_command_costs_one_bubble_at_n_shifts_1() {
    // Last word from a FIFO data pop (RAW, RAW_N_SHIFTS=1).
    let mut h = expander(1, raw_shift(1, 0), &[RAW | 1, 0x11, RAW | 1, 0x22]);
    assert_eq!(
        view(&run(&mut h, 0, 6)),
        [None, Some(0x11), None, Some(0x22)]
    );
    // Last word from the RAW expansion register (RAW_N_SHIFTS=2, count
    // ends on the second half of the data word — no discard involved).
    let mut h = expander(1, raw_shift(2, 8), &[RAW | 2, 0x2211, RAW | 1, 0x33]);
    assert_eq!(
        view(&run(&mut h, 0, 6)),
        [None, Some(0x11), Some(0x22), None, Some(0x33)]
    );
    // Last word from RAW_REPEAT recirculation.
    let mut h = expander(1, raw_shift(1, 0), &[RAW_REPEAT | 2, 0x44, RAW | 1, 0x55]);
    assert_eq!(
        view(&run(&mut h, 0, 6)),
        [None, Some(0x44), Some(0x44), None, Some(0x55)]
    );
}

#[test]
fn expander_raw_repeat_rotates_by_raw_shift_and_ignores_raw_n_shifts() {
    let mut h = expander(1, raw_shift(1, 8), &[RAW_REPEAT | 5, 0x4433_2211]);
    let s = run(&mut h, 0, 8);
    assert_eq!(
        view(&s),
        [
            None,
            Some(0x11),
            Some(0x22),
            Some(0x33),
            Some(0x44),
            Some(0x11)
        ]
    );
}

#[test]
fn expander_raw_repeat_infinite_runs_without_fifo() {
    let mut h = expander(1, raw_shift(1, 0), &[RAW_REPEAT, 0x5a]);
    let s = run(&mut h, 0, 50);
    assert_eq!(s.len(), 50);
    assert!(s[1..].iter().all(|x| x.shifted && x.p == 0x5a));
    assert!(h.is_active(), "infinite repeat never idles");
}

#[test]
fn expander_nop_consumes_a_cycle_and_no_data() {
    let mut h = expander(1, raw_shift(1, 0), &[NOP, NOP | 0x123, RAW | 1, 0x99]);
    let s = run(&mut h, 0, 6);
    assert_eq!(view(&s), [None, None, None, Some(0x99)]);
    assert_eq!(h.fifo_level(), 0);
}

#[test]
fn expander_ignores_command_upper_half_word() {
    let mut h = expander(1, raw_shift(1, 0), &[0xabcd_0000 | RAW | 1, 0x42]);
    assert_eq!(view(&run(&mut h, 0, 3)), [None, Some(0x42)]);
}

/// Output words of N_SHIFTS = 5, SHIFT = 2 with three lanes on pins 0, 2 and 4.
fn symbols(h: &mut Hstx, cycles: u64) -> Vec<u32> {
    let shifted: Vec<_> = run(h, 0, cycles)
        .into_iter()
        .filter(|s| s.shifted)
        .collect();
    shifted
        .as_chunks::<5>()
        .0
        .iter()
        .map(|word| {
            (0..30).fold(0, |w, i| {
                let (lane, bit) = (i / 10, i % 10);
                let s = word[bit / 2];
                let level = if bit % 2 == 0 { s.p } else { s.n } >> (2 * lane) & 1;
                w | u32::from(level) << i
            })
        })
        .collect()
}

fn dvi(expand_shift: u32, expand_tmds: u32, fifo: &[u32]) -> Hstx {
    let mut h = traced();
    for &w in fifo {
        h.push_fifo(w);
    }
    for lane in 0..3 {
        let at = 10 * lane;
        wr(&mut h, bit_reg(2 * lane), bitcfg(at, at + 1, false, false));
    }
    wr(&mut h, EXPAND_SHIFT, expand_shift);
    wr(&mut h, EXPAND_TMDS, expand_tmds);
    wr(&mut h, CSR, csr(true, true, 2, 5, 5, 0));
    h
}

/// pico-examples hstx/dvi_out_hstx_encoder: RGB332, four pixels per word.
const RGB332: u32 = 2 << 21 | 2 << 13 | 29 << 8 | 1 << 5 | 26;
const FOUR_PIXELS: u32 = 4 << 24 | 8 << 16 | 1 << 8;

#[test]
fn expander_tmds_encodes_rgb332_pixels() {
    // Black, white, black with the balance carried over; then a control symbol.
    let mut h = dvi(
        FOUR_PIXELS,
        RGB332,
        &[TMDS | 3, 0x0000_ff00, RAW | 1, 0x2ab, TMDS | 1, 0],
    );
    let black = 0x1004_0100;
    let got = symbols(&mut h, 40);
    assert_eq!(got.len(), 5);
    assert_eq!(got[0], black);
    // Blue has two bits, 0xc0; red and green three, 0xe0.
    let mut lanes = Lanes::default();
    let want: Vec<u32> = [[0, 0, 0], [0xc0, 0xe0, 0xe0], [0, 0, 0]]
        .iter()
        .map(|c| (0..3).fold(0, |w, i| w | lanes.encode(i, c[i], 7) << (10 * i)))
        .collect();
    assert_eq!(got[..3], want);
    assert_eq!(got[3], 0x2ab, "RAW bypasses the encoder");
    assert_eq!(got[4], black, "RAW starts the balance over");
}

#[test]
fn expander_tmds_repeat_rotates_by_enc_shift_and_keeps_one_word() {
    let mut h = dvi(
        FOUR_PIXELS,
        RGB332,
        &[0x3000 | 5, 0xff00_0000, 0xf000, 0xf000],
    );
    let got = symbols(&mut h, 40);
    assert_eq!(got.len(), 5);
    assert_eq!(got[0], 0x1004_0100);
    assert_eq!(got[1], 0x3fff_ffff, "black again, inverted");
    assert_ne!(got[3], got[2]);
    assert_eq!(h.fifo_level(), 0);
}

#[test]
fn coupled_mode_shows_pio_outputs_without_fifo_data() {
    let mut h = traced();
    wr(&mut h, bit_reg(0), bitcfg(24, 25, false, false));
    wr(&mut h, bit_reg(1), bitcfg(31, 0, true, false));
    wr(&mut h, bit_reg(2), bitcfg(3, 3, false, false));
    assert_eq!(h.coupled_pio(), None);
    wr(&mut h, CSR, csr(true, false, 1, 1, 1, 0) | 1 << 4 | 2 << 5);
    assert_eq!(h.coupled_pio(), Some(2));
    assert!(h.is_active());
    h.step_cycle(Tick(0), 0b0000_0001);
    assert_eq!((h.pad_p(), h.pad_n()), (0b011, 0b010));
    h.push_fifo(0xff00_0008);
    h.step_cycle(Tick(1), 0b1000_0010);
    assert_eq!((h.pad_p(), h.pad_n()), (0b100, 0b111));
    wr(&mut h, CSR, csr(false, false, 1, 1, 1, 0) | 1 << 4 | 2 << 5);
    assert!(!h.is_active());
}

#[test]
fn expander_reserved_opcode_stalls_deterministically_until_en_low() {
    for op in [0x4000, 0xe000] {
        let mut h = expander(1, raw_shift(1, 0), &[op | 2, 0x11, 0x22]);
        let s = run(&mut h, 0, 10);
        assert_eq!(view(&s), [None], "op {op:#x}: command popped, then stall");
        assert_eq!(h.expander_state(), ExpanderState::Reserved);
        assert_eq!(h.fifo_level(), 2, "following words are not consumed");
        assert!(!h.is_active(), "stall is idle (no busy loop)");
        // EN low resets the expander; the FIFO's next word becomes a command
        // (here 0x11 = RAW count 0x11).
        let c = h.read_ctrl(CSR);
        wr(&mut h, CSR, c & !1);
        assert_eq!(h.expander_state(), ExpanderState::NeedCommand);
        wr(&mut h, CSR, c);
        assert_eq!(view(&run(&mut h, 10, 3)), [None, Some(0x22)]);
    }
}

#[test]
fn expander_en_low_resets_mid_command() {
    let mut h = expander(1, raw_shift(1, 0), &[RAW | 5, 0x01, 0x02]);
    let _ = run(&mut h, 0, 2);
    assert_eq!(h.expander_state(), ExpanderState::Emitting);
    let c = h.read_ctrl(CSR);
    wr(&mut h, CSR, c & !1);
    assert_eq!(h.expander_state(), ExpanderState::NeedCommand);
    wr(&mut h, CSR, c);
    // 0x02 is now decoded as a command (RAW count 2) with no data yet.
    assert_eq!(view(&run(&mut h, 2, 3)), [None]);
    assert_eq!(h.expander_state(), ExpanderState::NeedInitialData);
}

// ---------------------------------------------------------------------------
// Observation plumbing
// ---------------------------------------------------------------------------

#[test]
fn trace_is_off_by_default_and_bounded_when_enabled() {
    let mut h = Hstx::new();
    h.push_fifo(0);
    wr(&mut h, CSR, csr(true, false, 1, 0, 1, 0));
    for t in 0..8 {
        h.step_cycle(Tick(t), 0);
    }
    assert!(h.take_trace().is_empty(), "no trace unless enabled");

    h.enable_trace(4);
    for t in 8..16 {
        h.step_cycle(Tick(t), 0);
    }
    let s = h.take_trace();
    assert_eq!(s.len(), 4, "bounded ring keeps the newest samples");
    assert_eq!(s[0].tick, Tick(12));
    assert_eq!(s[3].tick, Tick(15));
}

#[test]
fn deterministic_replay_same_inputs_same_trace() {
    let go = || {
        let mut h = expander(
            3,
            raw_shift(2, 5),
            &[NOP, RAW | 3, W0, W1, RAW_REPEAT | 4, 0x1234_5678, TMDS | 1],
        );
        run(&mut h, 0, 64)
    };
    assert_eq!(go(), go());
}

#[test]
fn a_running_state_stays_valid_when_the_divider_or_the_shift_count_shrinks() {
    let mut h = Hstx::new();
    wr(&mut h, CSR, csr(true, false, 1, 0, 0, 0));
    h.push_fifo(W0);
    run(&mut h, 0, 13);
    assert_eq!((h.clk_phase, h.shreg_count), (26, 13));
    wr(&mut h, CSR, csr(true, false, 1, 8, 2, 0));
    assert!(h.valid_saved_state());
    run(&mut h, 13, 1);
    assert!(h.clk_phase < 4);
    assert!(h.valid_saved_state());
}

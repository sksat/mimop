//! Property-based tests for the SPI (PL022) model: state-machine invariants
//! under random action sequences, plus loopback round-trip properties.

use proptest::prelude::*;

use mimop_rp2040::spi::Spi;

// Register offsets.
const CR0: u32 = 0x00;
const CR1: u32 = 0x04;
const DR: u32 = 0x08;
const SR: u32 = 0x0C;
const IMSC: u32 = 0x14;
const ICR: u32 = 0x20;

// SSPSR flags.
const SR_TFE: u32 = 1 << 0;
const SR_TNF: u32 = 1 << 1;
const SR_RNE: u32 = 1 << 2;
const SR_RFF: u32 = 1 << 3;

// SSPCR1.
const CR1_SSE: u32 = 1 << 1;
const CR1_LBM: u32 = 1 << 0;

// Interrupt bits.
const INT_ROR: u32 = 1 << 0;
const INT_RT: u32 = 1 << 1;

const FIFO_DEPTH: usize = 8;

#[derive(Debug, Clone)]
enum SpiAction {
    WriteDr(u16),
    ReadDr,
    InjectRx(u16),
    DrainTx,
    SetImsc(u32),
    ClearInt(u32),
}

fn arb_spi_action() -> impl Strategy<Value = SpiAction> {
    prop_oneof![
        any::<u16>().prop_map(SpiAction::WriteDr),
        Just(SpiAction::ReadDr),
        any::<u16>().prop_map(SpiAction::InjectRx),
        Just(SpiAction::DrainTx),
        (0u32..=0x0F).prop_map(SpiAction::SetImsc),
        (0u32..=0x0F).prop_map(SpiAction::ClearInt),
    ]
}

fn apply_action(spi: &mut Spi, action: &SpiAction) {
    match action {
        SpiAction::WriteDr(v) => {
            spi.write(DR, *v as u32);
        }
        SpiAction::ReadDr => {
            spi.read_dr();
        }
        SpiAction::InjectRx(v) => {
            spi.inject_rx(*v);
        }
        SpiAction::DrainTx => {
            spi.drain_tx();
        }
        SpiAction::SetImsc(v) => {
            spi.write(IMSC, *v);
        }
        SpiAction::ClearInt(v) => {
            spi.write(ICR, *v);
        }
    }
}

proptest! {
    /// SSPSR flags are always self-consistent:
    /// - TFE and TNF can both be set only when partially filled; when full,
    ///   TNF is clear; when empty, TFE is set.
    /// - RNE and RFF together describe occupancy consistently.
    #[test]
    fn sr_flags_consistent(actions in prop::collection::vec(arb_spi_action(), 0..60)) {
        let mut spi = Spi::new();
        // 8-bit, enabled, no loopback (so TX accumulates).
        spi.write(CR0, 0x07);
        spi.write(CR1, CR1_SSE);

        for action in &actions {
            apply_action(&mut spi, action);

            let sr = spi.read(SR);
            // TFE implies TNF (empty implies not full).
            if sr & SR_TFE != 0 {
                prop_assert!(sr & SR_TNF != 0, "TFE set but TNF clear: SR=0x{:X}", sr);
            }
            // RFF implies RNE (full implies not empty).
            if sr & SR_RFF != 0 {
                prop_assert!(sr & SR_RNE != 0, "RFF set but RNE clear: SR=0x{:X}", sr);
            }
            // RNE and not-RFF and empty are consistent: if RNE clear, RFF must be clear.
            if sr & SR_RNE == 0 {
                prop_assert!(sr & SR_RFF == 0, "RNE clear but RFF set: SR=0x{:X}", sr);
            }
        }
    }

    /// MIS always equals RIS & IMSC.
    #[test]
    fn mis_equals_ris_and_imsc(actions in prop::collection::vec(arb_spi_action(), 0..60)) {
        let mut spi = Spi::new();
        spi.write(CR0, 0x07);
        spi.write(CR1, CR1_SSE);

        for action in &actions {
            apply_action(&mut spi, action);
            let ris = spi.read(0x18);
            let imsc = spi.read(IMSC);
            let mis = spi.read(0x1C);
            prop_assert_eq!(mis, ris & imsc,
                "MIS ({:#X}) != RIS ({:#X}) & IMSC ({:#X})", mis, ris, imsc);
        }
    }

    /// Loopback preserves frame order: every written 8-bit frame comes back
    /// in order on the RX FIFO.
    #[test]
    fn loopback_preserves_order(frames in prop::collection::vec(any::<u8>(), 1..=FIFO_DEPTH)) {
        let mut spi = Spi::new();
        spi.write(CR0, 0x07); // 8-bit
        spi.write(CR1, CR1_SSE | CR1_LBM);

        for &f in &frames {
            spi.write(DR, f as u32);
        }
        spi.write(16,2); for t in 0..=frames.len() {spi.sync(t as u64*18,1,1,|_,_|0);}
        prop_assert!(spi.read(SR) & SR_TFE != 0, "TX should be empty after loopback");

        let mut read_back = Vec::new();
        for _ in 0..frames.len() {
            read_back.push(spi.read_dr() as u8);
        }
        prop_assert_eq!(read_back, frames, "loopback must preserve frame order");
    }

    /// Frames written in loopback are masked to the DSS width.
    #[test]
    fn loopback_masks_to_dss(dss in 3u32..=15u32, value in any::<u16>()) {
        let mut spi = Spi::new();
        spi.write(CR0, dss); // DSS field
        spi.write(CR1, CR1_SSE | CR1_LBM);
        spi.write(DR, value as u32); spi.write(16,2); spi.sync(0,1,1,|_,_|0); spi.sync(32,1,1,|_,_|0);

        let bits = dss + 1;
        let mask: u32 = if bits >= 16 { 0xFFFF } else { (1 << bits) - 1 };
        let got = spi.read_dr();
        prop_assert_eq!(got, (value as u32) & mask,
            "frame must be masked to {} bits", bits);
    }

    /// TX FIFO capacity is 8 (no loopback): extra writes are dropped.
    #[test]
    fn tx_fifo_capacity(extra in prop::collection::vec(any::<u8>(), 1..=8)) {
        let mut spi = Spi::new();
        spi.write(CR0, 0x07);
        spi.write(CR1, CR1_SSE); // no loopback -> TX accumulates

        for i in 0..FIFO_DEPTH as u32 {
            spi.write(DR, i);
        }
        prop_assert!(spi.read(SR) & SR_TNF == 0, "TNF clear at capacity");
        for &b in &extra {
            spi.write(DR, b as u32);
        }
        let drained = spi.drain_tx();
        prop_assert_eq!(drained.len(), FIFO_DEPTH, "TX FIFO holds exactly 8");
        for (i, &f) in drained.iter().enumerate() {
            prop_assert_eq!(f, i as u16);
        }
    }

    /// RX overrun is latched and clearable; over-filling never corrupts the
    /// existing 8 frames.
    #[test]
    fn rx_overrun_latches_and_clears(extra in 1usize..=8) {
        let mut spi = Spi::new();
        spi.write(CR0, 0x07);

        for i in 0..FIFO_DEPTH as u16 {
            spi.inject_rx(i);
        }
        prop_assert!(spi.read(SR) & SR_RFF != 0, "RFF set when full");
        prop_assert_eq!(spi.read(0x18) & INT_ROR, 0, "no overrun yet");

        for _ in 0..extra {
            spi.inject_rx(0xAA);
        }
        prop_assert!(spi.read(0x18) & INT_ROR != 0, "overrun latched");

        // Original 8 frames intact.
        for i in 0..FIFO_DEPTH as u16 {
            prop_assert_eq!(spi.read_dr() as u16, i);
        }
        // Clear overrun via ICR.
        spi.write(ICR, INT_ROR);
        prop_assert_eq!(spi.read(0x18) & INT_ROR, 0, "overrun cleared via ICR");
    }

    /// RT interrupt only latches when RX has data; ICR clears it.
    #[test]
    fn rt_interrupt_requires_data(inject in any::<bool>()) {
        let mut spi = Spi::new();
        spi.write(CR0, 0x07);
        spi.write(IMSC, INT_RT);
        if inject {
            spi.inject_rx(0x42);
        }
        spi.set_rx_timeout();
        let mis_rt = spi.read(0x1C) & INT_RT;
        if inject {
            prop_assert!(mis_rt != 0, "RT must latch when RX has data");
            spi.write(ICR, INT_RT);
            prop_assert_eq!(spi.read(0x18) & INT_RT, 0, "RT cleared via ICR");
        } else {
            prop_assert_eq!(mis_rt, 0, "RT must not latch with empty RX");
        }
    }
}

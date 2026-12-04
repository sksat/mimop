//! PIO (Programmable I/O) block — shared by RP2040 and RP2350.
//!
//! Phase R-4 / PIO P0: hoisted from `essiun_rp2040::pio` so RP2350
//! (PIO0/1/2) can mount the same `PioBlock` without duplicating ~7000
//! lines of state-machine, FIFO, and register code. Only the *INTR
//! family* register offsets diverge between RP2040 and RP2350 — that
//! divergence is captured by [`PioRegMap`] and consumed by the shared
//! [`registers`] implementation.
//!
//! Scope of P0: register-level R/W (CTRL, FSTAT, FDEBUG, FLEVEL,
//! TXF/RXF, INSTR_MEM, SMx_*, INTR/IRQ0_*/IRQ1_*) is parameterised by
//! [`PioRegMap`]. PIO execution (`PioBlock::step`), GPIO output merge,
//! DREQ pacing, IRQ→NVIC settling and RP2350-only extensions
//! (RXFx_PUTGETy, GPIOBASE, PUT/GET, cross-PIO IRQs) are out of scope
//! for P0 and deferred to P1+.

pub mod block;
pub mod execute;
pub mod instruction;
pub mod registers;

// ---------------------------------------------------------------------------
// PioRegMap — SoC-specific register layout (P0)
// ---------------------------------------------------------------------------

/// SoC-specific PIO global register offsets.
///
/// The CTRL/FSTAT/FDEBUG/FLEVEL block (0x000..0x010), the TX/RX FIFOs
/// (0x010..0x030), IRQ/IRQ_FORCE/INPUT_SYNC_BYPASS (0x030..0x040),
/// DBG_PADOUT/DBG_PADOE/DBG_CFGINFO (0x03C..0x048), INSTR_MEM
/// (0x048..0x0C8) and the per-SM register file (0x0C8..0x128) are
/// identical between RP2040 and RP2350, so they stay as fixed
/// `const`s in [`registers`]. Only the *INTR family* registers shift,
/// because RP2350 inserts the new `RXFx_PUTGETy` window (0x128..0x164)
/// and the optional `GPIOBASE` register (0x168) ahead of `INTR`.
///
/// The map is keyed by `&'static PioRegMap`, selected at construction
/// time via [`block::PioBlock::with_regmap`]. The two stock maps are
/// [`RP2040_PIO_MAP`] (default; preserves all existing call sites) and
/// [`RP2350_PIO_MAP`].
#[derive(Debug, Clone, Copy)]
pub struct PioRegMap {
    /// INTR — raw interrupt status (read-only).
    pub intr: u32,
    /// IRQ0_INTE — IRQ 0 enable mask.
    pub irq0_inte: u32,
    /// IRQ0_INTF — IRQ 0 force mask (RW, not W1C).
    pub irq0_intf: u32,
    /// IRQ0_INTS — IRQ 0 status (INTR & INTE | INTF).
    pub irq0_ints: u32,
    /// IRQ1_INTE — IRQ 1 enable mask.
    pub irq1_inte: u32,
    /// IRQ1_INTF — IRQ 1 force mask.
    pub irq1_intf: u32,
    /// IRQ1_INTS — IRQ 1 status.
    pub irq1_ints: u32,
    /// RP2350 only: `GPIOBASE` selector at 0x168. `None` on RP2040
    /// (the register does not exist). P0 leaves this register unwired
    /// even when `Some(_)`; the field exists so RP2350 mount sites can
    /// be added in P4 without re-plumbing.
    pub gpiobase: Option<u32>,
    /// PIO version reported in `DBG_CFGINFO.VERSION` (`bits[7:0]`):
    /// 0 for RP2040 PIO v0, 1 for RP2350 PIO v1. Firmware reads this to
    /// detect the RP2350 extensions (PUT/GET, cross-PIO IRQs, GPIOBASE).
    pub version: u8,
}

/// RP2040 PIO register layout (datasheet §3.7). INTR..IRQ1_INTS occupy
/// 0x128..0x140 contiguously; there is no RXFx_PUTGETy window and no
/// GPIOBASE register.
pub const RP2040_PIO_MAP: PioRegMap = PioRegMap {
    intr: 0x128,
    irq0_inte: 0x12C,
    irq0_intf: 0x130,
    irq0_ints: 0x134,
    irq1_inte: 0x138,
    irq1_intf: 0x13C,
    irq1_ints: 0x140,
    gpiobase: None,
    version: 0,
};

/// RP2350 PIO register layout (datasheet §11 — PIO register summary).
/// The RXFx_PUTGETy mailbox (0x128..0x164, 16×u32) and `GPIOBASE`
/// (0x168) are inserted ahead of `INTR`, shifting the interrupt block
/// down by 0x44. Only `INTR..IRQ1_INTS` differs in offset from
/// RP2040 — the layout *shape* (7 contiguous u32s) is identical.
pub const RP2350_PIO_MAP: PioRegMap = PioRegMap {
    intr: 0x16C,
    irq0_inte: 0x170,
    irq0_intf: 0x174,
    irq0_ints: 0x178,
    irq1_inte: 0x17C,
    irq1_intf: 0x180,
    irq1_ints: 0x184,
    gpiobase: Some(0x168),
    version: 1,
};

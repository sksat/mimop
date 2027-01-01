//! RP2040 power-on state machine (datasheet §2.13).
//!
//! FRCE_OFF.SIO resets the modelled GPIO output/enable state, spinlocks,
//! inter-core FIFOs and dividers. It does not reset external pad levels or
//! unrelated peripherals. PROC1 entering reset returns core 1 to its ROM
//! handshake. The stages before SIO lose their register state, and the bus cannot
//! reach a stage until it leaves reset. Memory contents survive.
//! Power rails and the time a stage needs are not specified; a released stage is ready
//! on the next tick.

use crate::bus::WriteKind;

const DOMAIN_MASK: u32 = 0x1_ffff;
/// Every stage before SIO.
pub(crate) const STAGES: u32 = 0x3fff;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Psm {
    frce_on: u32,
    frce_off: u32,
    wdsel: u32,
    /// Cached DONE: it changes only on FRCE_ON/FRCE_OFF writes, and the
    /// inter-core FIFO path reads DONE.PROC1 on every FIFO event.
    done: u32,
}

impl Default for Psm {
    fn default() -> Self {
        Self {
            frce_on: 0,
            frce_off: 0,
            wdsel: 0,
            done: DOMAIN_MASK,
        }
    }
}

impl Psm {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(address: u32) -> bool {
        (0x4001_0000..0x4001_1000).contains(&address)
    }

    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.frce_on,
            4 => self.frce_off,
            8 => self.wdsel,
            12 => self.done,
            _ => 0,
        }
    }

    pub fn done(&self, bit: u32) -> bool {
        self.done & (1 << bit) != 0
    }

    /// Blocks in reset, as the clock gates that stop the same accesses.
    pub(crate) fn held(&self) -> u64 {
        if self.done == DOMAIN_MASK {
            return 0;
        }
        crate::clocks::gate::STAGES
            .iter()
            .enumerate()
            .filter(|&(stage, _)| !self.done(stage as u32))
            .fold(0, |held, (_, &bit)| held | 1 << bit)
    }

    /// §2.13: each stage follows the previous one unless forced on.
    fn derive_done(&self) -> u32 {
        self.derive_done_with_off(self.frce_off)
    }

    fn derive_done_with_off(&self, off: u32) -> u32 {
        let mut done = 0;
        let mut previous_on = true;
        for bit in 0..17 {
            let on = off & (1 << bit) == 0 && (previous_on || self.frce_on & (1 << bit) != 0);
            if on {
                done |= 1 << bit;
            }
            previous_on = on;
        }
        done
    }

    /// Domains whose DONE would fall when WDSEL forces stages off.
    pub fn watchdog_reset_domains(&self) -> u32 {
        self.done & !self.derive_done_with_off(self.frce_off | self.wdsel)
    }

    /// Returns the domains whose DONE bit fell, i.e. that entered reset.
    /// Side effects follow DONE rather than FRCE_OFF because a stage also
    /// resets when an earlier stage does and its own FRCE_ON is clear.
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) -> u32 {
        let old_done = self.done;
        let reg = match offset {
            0 => &mut self.frce_on,
            4 => &mut self.frce_off,
            8 => &mut self.wdsel,
            _ => return 0,
        };
        *reg = kind.apply(*reg, value) & DOMAIN_MASK;
        self.done = self.derive_done();
        old_done & !self.done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::WriteKind;

    #[test]
    fn reset_and_chain() {
        let mut psm = Psm::new();
        assert_eq!(psm.read(0), 0);
        assert_eq!(psm.read(4), 0);
        assert_eq!(psm.read(8), 0);
        assert_eq!(psm.read(12), 0x1ffff);
        psm.write(4, 1 << 14, WriteKind::Normal);
        assert_eq!(psm.read(12) & (0b111 << 14), 0);
        psm.write(0, 1 << 15, WriteKind::Normal);
        assert_eq!(psm.read(12) & (1 << 15), 1 << 15);
        assert_eq!(psm.read(12) & (1 << 16), 1 << 16);
        psm.write(4, 0, WriteKind::Normal);
        assert_eq!(psm.read(12), 0x1ffff);
    }

    #[test]
    fn write_reports_domains_entering_reset_through_the_chain() {
        let mut psm = Psm::new();
        // SIO forced off without FRCE_ON.PROC0 takes PROC0 and PROC1 down too.
        assert_eq!(psm.write(4, 1 << 14, WriteKind::Normal), 0b111 << 14);
        assert_eq!(psm.write(4, 0, WriteKind::Normal), 0);
        // embassy-rp pre_init: hold PROC0 on, then reset SIO and PROC1.
        assert_eq!(psm.write(0, 1 << 15, WriteKind::Normal), 0);
        assert_eq!(
            psm.write(4, (1 << 14) | (1 << 16), WriteKind::Normal),
            (1 << 14) | (1 << 16)
        );
    }

    #[test]
    fn aliases_masks_and_read_only_done() {
        let mut psm = Psm::new();
        psm.write(0, 1 << 14, WriteKind::Set);
        psm.write(0, 1 << 15, WriteKind::Xor);
        assert_eq!(psm.read(0), 0xc000);
        psm.write(0, 1 << 14, WriteKind::Clr);
        assert_eq!(psm.read(0), 0x8000);
        psm.write(8, u32::MAX, WriteKind::Normal);
        assert_eq!(psm.read(8), 0x1ffff);
        psm.write(12, 0, WriteKind::Normal);
        assert_eq!(psm.read(12), 0x1ffff);
    }

    #[test]
    fn watchdog_cascade_stops_at_forced_on_stage() {
        let mut psm = Psm::new();
        psm.write(0, 1 << 14, WriteKind::Normal);
        psm.write(8, 1 << 3, WriteKind::Normal);
        assert_eq!(psm.watchdog_reset_domains(), ((1 << 14) - (1 << 3)));
        assert_eq!(psm.read(12), 0x1ffff);
    }
}

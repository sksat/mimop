//! ARMv7-M NVIC register state (DDI 0403E B3.4).
use essiun_core::bus::BusError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt::Debug, ops::Index, ops::IndexMut};

/// Interrupt positions and reserved gaps from the SoC's vector table.
pub trait NvicGeometry: 'static {
    /// One 32-bit word per group of up to 32 positions.
    type Words: NvicWords;
    /// One byte per position, including reserved gaps.
    type Priorities: NvicPriorities;
    /// Number of external interrupt positions, including gaps.
    const IRQ_COUNT: usize;
    /// High bits shared by NVIC_IPR and SCB_SHPR (CMSIS __NVIC_PRIO_BITS).
    const PRIORITY_BITS: u32;
    /// Only implemented positions may latch writes or peripheral levels.
    const IMPLEMENTED: &'static [u32];
    /// An interrupt that only some parts of this chip type have.
    const OPTIONAL_IRQ: Option<usize> = None;
}

/// Fixed arrays preserve the snapshot's tuple encoding without a length prefix.
pub trait NvicWords:
    Copy
    + Debug
    + Eq
    + AsRef<[u32]>
    + Index<usize, Output = u32>
    + IndexMut<usize>
    + IntoIterator<Item = u32>
    + Serialize
    + for<'de> Deserialize<'de>
{
    const LEN: usize;
    const ZERO: Self;
    fn from_fn(f: impl FnMut(usize) -> u32) -> Self;
}

impl<const N: usize> NvicWords for [u32; N]
where
    Self: Serialize + for<'de> Deserialize<'de>,
{
    const LEN: usize = N;
    const ZERO: Self = [0; N];
    fn from_fn(f: impl FnMut(usize) -> u32) -> Self {
        std::array::from_fn(f)
    }
}

/// Priority arrays use the length-prefixed state codec even for small geometries.
pub trait NvicPriorities:
    Copy + Debug + Eq + AsRef<[u8]> + Index<usize, Output = u8> + IndexMut<usize>
{
    const LEN: usize;
    const ZERO: Self;
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
    fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error>;
}

impl<const N: usize> NvicPriorities for [u8; N] {
    const LEN: usize = N;
    const ZERO: Self = [0; N];
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        essiun_core::state::array::serialize(self, serializer)
    }
    fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        essiun_core::state::array::deserialize(deserializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
/// Raw NVIC register and line state at a snapshot boundary (DDI 0403E B3.4).
pub struct NvicState<G: NvicGeometry> {
    /// ISER/ICER enable bits (DDI 0403E B3.4.4).
    pub enabled: G::Words,
    /// ISPR/ICPR pending bits (DDI 0403E B3.4.5).
    pub pending: G::Words,
    /// IABR active bits (DDI 0403E B3.4.6).
    pub active: G::Words,
    /// Sampled peripheral line levels retained across returns (DDI 0403E B1.5.5).
    pub line: G::Words,
    /// IPR priority bytes, with unimplemented low bits zero (DDI 0403E B3.4.7).
    #[serde(with = "NvicPriorities")]
    pub priority: G::Priorities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
/// Model ISER, ICER, ISPR, ICPR, IABR, IPR and STIR for the SoC vector table (DDI 0403E B3.4).
pub struct Nvic<G: NvicGeometry> {
    #[serde(skip)]
    optional: bool,
    enabled: G::Words,
    pending: G::Words,
    active: G::Words,
    line: G::Words,
    #[serde(with = "NvicPriorities")]
    priority: G::Priorities,
}
impl<G: NvicGeometry> Nvic<G> {
    pub(crate) const PRIORITY_MASK: u8 = u8::MAX << (8 - G::PRIORITY_BITS);

    /// Reset all interrupt enables, pending, active, lines and priorities (DDI 0403E B3.4).
    pub fn new() -> Self {
        const {
            assert!(G::PRIORITY_BITS >= 3 && G::PRIORITY_BITS <= 8);
            assert!(G::IRQ_COUNT <= 496);
            assert!(G::Words::LEN == G::IRQ_COUNT.div_ceil(32));
            assert!(G::Priorities::LEN == G::IRQ_COUNT);
            assert!(G::IMPLEMENTED.len() == G::Words::LEN);
            if let Some(irq) = G::OPTIONAL_IRQ {
                assert!(irq < G::IRQ_COUNT);
                assert!(G::IMPLEMENTED[irq / 32] & (1 << (irq % 32)) == 0);
            }
            let tail = G::IRQ_COUNT % 32;
            if tail != 0 {
                assert!(G::IMPLEMENTED[G::Words::LEN - 1] >> tail == 0);
            }
        }
        Self {
            optional: false,
            enabled: G::Words::ZERO,
            pending: G::Words::ZERO,
            active: G::Words::ZERO,
            line: G::Words::ZERO,
            priority: G::Priorities::ZERO,
        }
    }
    /// Only the owning SoC determines the variant, including after deserialization.
    pub fn configure_optional_irq(&mut self, present: bool) {
        self.optional = present;
    }
    fn mask(&self, i: usize) -> u32 {
        let mut mask = G::IMPLEMENTED[i];
        if let Some(irq) = G::OPTIONAL_IRQ
            && irq / 32 == i
            && self.optional
        {
            mask |= 1 << (irq % 32);
        }
        mask
    }
    pub fn valid_geometry(&self) -> bool {
        (0..G::Words::LEN).all(|i| {
            (self.enabled[i] | self.pending[i] | self.active[i]) & !self.mask(i) == 0
                && self.line[i] & !self.mask(i) == 0
        }) && self
            .priority
            .as_ref()
            .iter()
            .enumerate()
            .all(|(irq, &p)| p == 0 || (p & !Self::PRIORITY_MASK == 0 && self.bit(irq).is_some()))
    }
    fn bit(&self, irq: usize) -> Option<(usize, u32)> {
        (irq < G::IRQ_COUNT && self.mask(irq / 32) & (1 << (irq % 32)) != 0)
            .then_some((irq / 32, 1 << (irq % 32)))
    }
    /// Reads check only the range: writes and state validation keep the bits
    /// of reserved positions and of an absent optional interrupt clear.
    fn position(irq: usize) -> Option<(usize, u32)> {
        (irq < G::IRQ_COUNT).then_some((irq / 32, 1 << (irq % 32)))
    }
    /// Report the ISER enable bit; reserved positions read false (DDI 0403E B3.4.4).
    pub fn is_enabled(&self, irq: usize) -> bool {
        Self::position(irq).is_some_and(|(i, b)| self.enabled[i] & b != 0)
    }
    /// Report the ISPR pending bit independent of enable (DDI 0403E B3.4.5).
    pub fn is_pending(&self, irq: usize) -> bool {
        Self::position(irq).is_some_and(|(i, b)| self.pending[i] & b != 0)
    }
    /// Report the IABR active bit; reserved positions read false (DDI 0403E B3.4.6).
    pub fn is_active(&self, irq: usize) -> bool {
        Self::position(irq).is_some_and(|(i, b)| self.active[i] & b != 0)
    }
    /// Return the implemented IPR priority byte, or zero out of range (DDI 0403E B3.4.7).
    pub fn priority(&self, irq: usize) -> u8 {
        self.priority.as_ref().get(irq).copied().unwrap_or(0)
    }
    /// Set the ISPR bit for an implemented position (DDI 0403E B3.4.5).
    pub fn set_pending(&mut self, irq: usize) {
        if let Some((i, b)) = self.bit(irq) {
            self.pending[i] |= b;
        }
    }
    /// Clear the ISPR bit on exception entry (DDI 0403E B1.5.6).
    pub fn clear_pending(&mut self, irq: usize) {
        if let Some((i, b)) = self.bit(irq) {
            self.pending[i] &= !b;
        }
    }
    /// Set or clear the IABR bit as handler activity changes (DDI 0403E B3.4.6).
    pub fn set_active(&mut self, irq: usize, active: bool) {
        if let Some((i, b)) = self.bit(irq) {
            if active {
                self.active[i] |= b;
            } else {
                self.active[i] &= !b;
            }
        }
    }
    /// Sample a peripheral line and pend it when asserted outside its handler (DDI 0403E B1.5.5).
    pub fn set_line(&mut self, irq: usize, level: bool) {
        if irq < G::IRQ_COUNT && G::IMPLEMENTED[irq / 32] & (1 << (irq % 32)) != 0 {
            self.sample(irq, level);
        }
    }
    /// Sample the line of [`NvicGeometry::OPTIONAL_IRQ`]. SoCs sample every other
    /// line in loops, so those do not test for it.
    pub fn set_optional_line(&mut self, level: bool) {
        if let Some(irq) = G::OPTIONAL_IRQ
            && self.optional
        {
            self.sample(irq, level);
        }
    }
    fn sample(&mut self, irq: usize, level: bool) {
        let (i, b) = (irq / 32, 1 << (irq % 32));
        if level {
            self.line[i] |= b;
            if self.active[i] & b == 0 {
                self.pending[i] |= b;
            }
        } else {
            self.line[i] &= !b;
        }
    }
    /// ICPR can clear pending without changing the sampled peripheral levels.
    /// Apply after all deassertions so a falling line cannot re-pend (DDI 0403E B1.5.5).
    pub fn repend_held(&mut self) {
        for i in 0..self.line.as_ref().len() {
            self.pending[i] |= self.line[i] & !self.active[i];
        }
    }
    /// Report whether a held peripheral line requires re-pending on return (DDI 0403E B1.5.8).
    pub fn line_level(&self, irq: usize) -> bool {
        Self::position(irq).is_some_and(|(i, b)| self.line[i] & b != 0)
    }
    /// Return the highest-priority enabled pending IRQ for ICSR.VECTPENDING (DDI 0403E B3.2.4).
    pub fn highest_pending_enabled(&self) -> Option<(usize, u8)> {
        (0..G::IRQ_COUNT)
            .filter(|&irq| self.is_pending(irq) && self.is_enabled(irq))
            .min_by_key(|&irq| (self.priority(irq), irq))
            .map(|irq| (irq, self.priority(irq)))
    }
    /// Report any raw pending IRQ for ICSR.ISRPENDING, regardless of enable (DDI 0403E B3.2.4).
    pub fn any_pending(&self) -> bool {
        self.pending.as_ref().iter().any(|&v| v != 0)
    }
    /// Inspect raw pending transitions, including disabled IRQs.
    pub fn pending_words(&self) -> G::Words {
        self.pending
    }
    /// Inspect active external handlers for exception-return integrity.
    pub fn active_words(&self) -> G::Words {
        self.active
    }
    /// Report whether pending and enable intersect at any implemented position (DDI 0403E B3.4.4-B3.4.5).
    pub fn any_pending_enabled(&self) -> bool {
        (0..G::Words::LEN).any(|i| self.pending[i] & self.enabled[i] != 0)
    }
    /// Iterate deliverable external exception numbers in vector order.
    pub fn pending_enabled_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        Self::set_exceptions(G::Words::from_fn(|i| self.pending[i] & self.enabled[i]))
    }
    /// Iterate active external exception numbers in vector order.
    pub fn active_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        Self::set_exceptions(self.active)
    }
    fn set_exceptions(words: G::Words) -> impl Iterator<Item = u16> {
        words.into_iter().enumerate().flat_map(|(index, mut bits)| {
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let bit = bits.trailing_zeros();
                bits &= bits - 1;
                Some(16 + (index as u16) * 32 + bit as u16)
            })
        })
    }
    /// Capture register and line state without changing pending bits (DDI 0403E B3.4).
    pub fn snapshot(&self) -> NvicState<G> {
        NvicState {
            enabled: self.enabled,
            pending: self.pending,
            active: self.active,
            line: self.line,
            priority: self.priority,
        }
    }
    /// Count active external handlers for exception-return integrity (DDI 0403E B1.5.8).
    pub fn active_count(&self) -> u32 {
        self.active.as_ref().iter().map(|v| v.count_ones()).sum()
    }
    /// Read ISER/ICER, ISPR/ICPR, IABR and IPR; STIR reads fault (DDI 0403E B3.4).
    pub fn read(&self, address: u32) -> Result<u32, BusError> {
        let off = address.wrapping_sub(0xe000_e000);
        let idx = ((off & 0x7f) / 4) as usize;
        let v = match off {
            0x100..=0x17c => self.enabled.as_ref().get(idx).copied().unwrap_or(0),
            0x180..=0x1fc => self.enabled.as_ref().get(idx).copied().unwrap_or(0),
            0x200..=0x27c => self.pending.as_ref().get(idx).copied().unwrap_or(0),
            0x280..=0x2fc => self.pending.as_ref().get(idx).copied().unwrap_or(0),
            0x300..=0x37c => self.active.as_ref().get(idx).copied().unwrap_or(0),
            0x400..=0x7fc => {
                let start = ((off - 0x400) / 4) as usize * 4;
                (0..4)
                    .map(|lane| {
                        (self
                            .priority
                            .as_ref()
                            .get(start + lane)
                            .copied()
                            .unwrap_or(0) as u32)
                            << (lane * 8)
                    })
                    .fold(0, |a, b| a | b)
            }
            // STIR is write-only in DDI 0403E B3.4.3; retain the prior unmapped-read fault.
            _ => return Err(BusError::Unmapped { address }),
        };
        Ok(v)
    }
    /// Apply set/clear register semantics, IPR masking and STIR requests (DDI 0403E B3.4).
    pub fn write(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        let off = address.wrapping_sub(0xe000_e000);
        let idx = ((off & 0x7f) / 4) as usize;
        match off {
            0x100..=0x17c => {
                if idx < G::Words::LEN {
                    self.enabled[idx] |= value & self.mask(idx);
                }
            }
            0x180..=0x1fc => {
                if idx < G::Words::LEN {
                    self.enabled[idx] &= !value;
                }
            }
            0x200..=0x27c => {
                if idx < G::Words::LEN {
                    self.pending[idx] |= value & self.mask(idx);
                }
            }
            0x280..=0x2fc => {
                if idx < G::Words::LEN {
                    self.pending[idx] &= !value;
                }
            }
            0x300..=0x37c => {} // IABR is read-only; writes are ignored architecturally.
            0x400..=0x7fc => {
                let start = ((off - 0x400) / 4) as usize * 4;
                for lane in 0..4 {
                    let irq = start + lane;
                    if self.bit(irq).is_some() {
                        self.priority[irq] = ((value >> (lane * 8)) as u8) & Self::PRIORITY_MASK;
                    }
                }
            }
            0xf00 => self.set_pending((value & 0x1ff) as usize),
            _ => return Err(BusError::Unmapped { address }),
        }
        Ok(())
    }
    /// Read an aligned IPR byte or halfword, faulting outside IPR (DDI 0403E B3.4.7).
    pub fn read_lane(&self, address: u32, bytes: u32) -> Result<u32, BusError> {
        if !(0xe000_e400..0xe000_e800).contains(&address)
            || address & (bytes - 1) != 0
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        Ok((self.read(address & !3)? >> ((address & 3) * 8)) & (u32::MAX >> (32 - bytes * 8)))
    }
    /// Write an aligned IPR byte or halfword with low priority bits masked (DDI 0403E B3.4.7).
    pub fn write_lane(&mut self, address: u32, bytes: u32, value: u32) -> Result<(), BusError> {
        if !(0xe000_e400..0xe000_e800).contains(&address)
            || address & (bytes - 1) != 0
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        let base = address & !3;
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - bytes * 8)) << shift;
        self.write(base, (self.read(base)? & !mask) | ((value << shift) & mask))
    }
}
impl<G: NvicGeometry> Default for Nvic<G> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct FourWords;

#[cfg(test)]
impl NvicGeometry for FourWords {
    type Words = [u32; 4];
    type Priorities = [u8; 97];
    const IRQ_COUNT: usize = 97;
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] = &[u32::MAX, u32::MAX, u32::MAX, 1];
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestIrqs;

    impl NvicGeometry for TestIrqs {
        type Words = [u32; 1];
        type Priorities = [u8; 32];
        const IRQ_COUNT: usize = 32;
        const PRIORITY_BITS: u32 = 4;
        const IMPLEMENTED: &'static [u32] = &[u32::MAX];
    }

    #[test]
    fn arbitration_queries_and_level_latch() {
        let mut nvic = Nvic::<TestIrqs>::new();
        nvic.write(0xe000_e100, 3).unwrap();
        nvic.write(0xe000_e400, 0x2020).unwrap();
        nvic.set_line(1, true);
        nvic.set_pending(0);
        assert_eq!(nvic.highest_pending_enabled(), Some((0, 0x20)));
        nvic.set_active(1, true);
        nvic.clear_pending(1);
        assert!(nvic.line_level(1));
        assert!(!nvic.is_pending(1));
        nvic.set_line(1, true);
        assert!(!nvic.is_pending(1));
        nvic.set_active(1, false);
        assert!(nvic.line_level(1));
        nvic.repend_held();
        assert!(nvic.is_pending(1));
    }

    struct Variant;
    impl NvicGeometry for Variant {
        type Words = [u32; 1];
        type Priorities = [u8; 32];
        const IRQ_COUNT: usize = 32;
        const PRIORITY_BITS: u32 = 4;
        const IMPLEMENTED: &'static [u32] = &[0xffff_ff0f];
        const OPTIONAL_IRQ: Option<usize> = Some(5);
    }

    #[test]
    fn optional_irq_exists_only_when_configured() {
        for present in [false, true] {
            let mut nvic = Nvic::<Variant>::new();
            nvic.configure_optional_irq(present);
            nvic.write(0xe000_e100, u32::MAX).unwrap();
            nvic.write(0xe000_e404, u32::MAX).unwrap();
            nvic.set_line(5, true);
            assert!(!nvic.is_pending(5));
            nvic.set_optional_line(true);
            assert_eq!(nvic.line_level(5), present);
            assert_eq!(nvic.is_enabled(5) && nvic.is_pending(5), present);
            assert_eq!(nvic.priority(5) != 0, present);
            assert!(!nvic.is_enabled(6));
            assert!(nvic.valid_geometry());
            nvic.configure_optional_irq(false);
            assert_eq!(nvic.valid_geometry(), !present);
        }
    }

    #[test]
    fn irq_96_occupies_the_fourth_word() {
        let mut nvic = Nvic::<FourWords>::new();
        nvic.write(0xe000_e10c, u32::MAX).unwrap();
        nvic.write(0xe000_e20c, u32::MAX).unwrap();
        nvic.write(0xe000_e460, u32::MAX).unwrap();
        assert_eq!(nvic.read(0xe000_e10c), Ok(1));
        assert_eq!(nvic.read(0xe000_e20c), Ok(1));
        assert_eq!(nvic.read(0xe000_e460), Ok(0xf0));
        assert!(nvic.any_pending_enabled());
        assert_eq!(nvic.highest_pending_enabled(), Some((96, 0xf0)));
        assert!(nvic.pending_enabled_exceptions().eq([112]));

        nvic.write(0xe000_e28c, 1).unwrap();
        nvic.set_active(96, true);
        nvic.set_line(96, true);
        nvic.repend_held();
        assert!(!nvic.any_pending());
        assert!(nvic.active_exceptions().eq([112]));
        nvic.set_active(96, false);
        nvic.repend_held();
        assert_eq!(nvic.snapshot().pending, [0, 0, 0, 1]);
        nvic.write(0xe000_e18c, 1).unwrap();
        assert!(!nvic.any_pending_enabled());
    }
}

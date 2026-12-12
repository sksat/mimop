//! STM32F103 NVIC register state (DDI 0403E B3.4; RM0008 Table 63).
use essiun_core::bus::BusError;

/// Medium-density parts implement WWDG through USBWakeUp without gaps (RM0008 Table 63).
pub const IRQ_COUNT: usize = 43;
pub const IMPLEMENTED: [u32; 2] = [u32::MAX, 0x7ff];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Raw NVIC register and line state at a snapshot boundary (DDI 0403E B3.4).
pub struct NvicState {
    /// ISER/ICER enable bits (DDI 0403E B3.4.4).
    pub enabled: [u32; 2],
    /// ISPR/ICPR pending bits (DDI 0403E B3.4.5).
    pub pending: [u32; 2],
    /// IABR active bits (DDI 0403E B3.4.6).
    pub active: [u32; 2],
    /// Sampled peripheral line levels retained across returns (DDI 0403E B1.5.5).
    pub line: [u32; 2],
    /// IPR priority bytes, with unimplemented low bits zero (DDI 0403E B3.4.7).
    #[serde(with = "essiun_core::state::array")]
    pub priority: [u8; IRQ_COUNT],
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Model ISER, ICER, ISPR, ICPR, IABR, IPR and STIR for RM0008 Table 63 positions (DDI 0403E B3.4).
pub struct Nvic {
    enabled: [u32; 2],
    pending: [u32; 2],
    active: [u32; 2],
    line: [u32; 2],
    #[serde(with = "essiun_core::state::array")]
    priority: [u8; IRQ_COUNT],
}
impl Nvic {
    /// Reset all interrupt enables, pending, active, lines and priorities (DDI 0403E B3.4).
    pub fn new() -> Self {
        Self {
            enabled: [0; 2],
            pending: [0; 2],
            active: [0; 2],
            line: [0; 2],
            priority: [0; IRQ_COUNT],
        }
    }
    fn bit(irq: usize) -> Option<(usize, u32)> {
        (irq < IRQ_COUNT && IMPLEMENTED[irq / 32] & (1 << (irq % 32)) != 0)
            .then_some((irq / 32, 1 << (irq % 32)))
    }
    /// Report the ISER enable bit; reserved positions read false (DDI 0403E B3.4.4).
    pub fn is_enabled(&self, irq: usize) -> bool {
        Self::bit(irq).is_some_and(|(i, b)| self.enabled[i] & b != 0)
    }
    /// Report the ISPR pending bit independent of enable (DDI 0403E B3.4.5).
    pub fn is_pending(&self, irq: usize) -> bool {
        Self::bit(irq).is_some_and(|(i, b)| self.pending[i] & b != 0)
    }
    /// Report the IABR active bit; reserved positions read false (DDI 0403E B3.4.6).
    pub fn is_active(&self, irq: usize) -> bool {
        Self::bit(irq).is_some_and(|(i, b)| self.active[i] & b != 0)
    }
    /// Return the implemented IPR priority byte, or zero out of range (DDI 0403E B3.4.7).
    pub fn priority(&self, irq: usize) -> u8 {
        self.priority.get(irq).copied().unwrap_or(0)
    }
    /// Set the ISPR bit for an implemented position (DDI 0403E B3.4.5).
    pub fn set_pending(&mut self, irq: usize) {
        if let Some((i, b)) = Self::bit(irq) {
            self.pending[i] |= b;
        }
    }
    /// Clear the ISPR bit on exception entry (DDI 0403E B1.5.6).
    pub fn clear_pending(&mut self, irq: usize) {
        if let Some((i, b)) = Self::bit(irq) {
            self.pending[i] &= !b;
        }
    }
    /// Set or clear the IABR bit as handler activity changes (DDI 0403E B3.4.6).
    pub fn set_active(&mut self, irq: usize, active: bool) {
        if let Some((i, b)) = Self::bit(irq) {
            if active {
                self.active[i] |= b;
            } else {
                self.active[i] &= !b;
            }
        }
    }
    /// Sample a peripheral line and pend it when asserted outside its handler (DDI 0403E B1.5.5).
    pub fn set_line(&mut self, irq: usize, level: bool) {
        if let Some((i, b)) = Self::bit(irq) {
            if level {
                self.line[i] |= b;
                if self.active[i] & b == 0 {
                    self.pending[i] |= b;
                }
            } else {
                self.line[i] &= !b;
            }
        }
    }
    // ICPR can clear pending without changing the sampled peripheral levels.
    // Apply after all deassertions so a falling line cannot re-pend (DDI 0403E B1.5.5).
    pub(crate) fn repend_held(&mut self) {
        for i in 0..self.line.len() {
            self.pending[i] |= self.line[i] & !self.active[i];
        }
    }
    /// Report whether a held peripheral line requires re-pending on return (DDI 0403E B1.5.8).
    pub fn line_level(&self, irq: usize) -> bool {
        Self::bit(irq).is_some_and(|(i, b)| self.line[i] & b != 0)
    }
    /// Return the highest-priority enabled pending IRQ for ICSR.VECTPENDING (DDI 0403E B3.2.4).
    pub fn highest_pending_enabled(&self) -> Option<(usize, u8)> {
        (0..IRQ_COUNT)
            .filter(|&irq| self.is_pending(irq) && self.is_enabled(irq))
            .min_by_key(|&irq| (self.priority(irq), irq))
            .map(|irq| (irq, self.priority(irq)))
    }
    /// Report any raw pending IRQ for ICSR.ISRPENDING, regardless of enable (DDI 0403E B3.2.4).
    pub fn any_pending(&self) -> bool {
        self.pending.iter().any(|&v| v != 0)
    }
    /// Inspect raw pending transitions, including disabled IRQs.
    pub(crate) fn pending_words(&self) -> [u32; 2] {
        self.pending
    }
    pub(crate) fn active_words(&self) -> [u32; 2] {
        self.active
    }
    /// Report whether pending and enable intersect at any implemented position (DDI 0403E B3.4.4-B3.4.5).
    pub fn any_pending_enabled(&self) -> bool {
        (0..IMPLEMENTED.len()).any(|i| self.pending[i] & self.enabled[i] != 0)
    }
    /// Iterate deliverable external exception numbers in vector order.
    pub(crate) fn pending_enabled_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        Self::set_exceptions(std::array::from_fn(|i| self.pending[i] & self.enabled[i]))
    }
    /// Iterate active external exception numbers in vector order.
    pub(crate) fn active_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        Self::set_exceptions(self.active)
    }
    fn set_exceptions(words: [u32; 2]) -> impl Iterator<Item = u16> {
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
    pub fn snapshot(&self) -> NvicState {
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
        self.active.iter().map(|v| v.count_ones()).sum()
    }
    /// Read ISER/ICER, ISPR/ICPR, IABR and IPR; STIR reads fault (DDI 0403E B3.4).
    pub fn read(&self, address: u32) -> Result<u32, BusError> {
        let off = address.wrapping_sub(0xe000_e000);
        let idx = ((off & 0x7f) / 4) as usize;
        let v = match off {
            0x100..=0x17c => self.enabled.get(idx).copied().unwrap_or(0),
            0x180..=0x1fc => self.enabled.get(idx).copied().unwrap_or(0),
            0x200..=0x27c => self.pending.get(idx).copied().unwrap_or(0),
            0x280..=0x2fc => self.pending.get(idx).copied().unwrap_or(0),
            0x300..=0x37c => self.active.get(idx).copied().unwrap_or(0),
            0x400..=0x7fc => {
                let start = ((off - 0x400) / 4) as usize * 4;
                (0..4)
                    .map(|lane| {
                        (self.priority.get(start + lane).copied().unwrap_or(0) as u32) << (lane * 8)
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
                if idx < IMPLEMENTED.len() {
                    self.enabled[idx] |= value & IMPLEMENTED[idx];
                }
            }
            0x180..=0x1fc => {
                if idx < IMPLEMENTED.len() {
                    self.enabled[idx] &= !value;
                }
            }
            0x200..=0x27c => {
                if idx < IMPLEMENTED.len() {
                    self.pending[idx] |= value & IMPLEMENTED[idx];
                }
            }
            0x280..=0x2fc => {
                if idx < IMPLEMENTED.len() {
                    self.pending[idx] &= !value;
                }
            }
            0x300..=0x37c => {} // IABR is read-only; writes are ignored architecturally.
            0x400..=0x7fc => {
                let start = ((off - 0x400) / 4) as usize * 4;
                for lane in 0..4 {
                    let irq = start + lane;
                    if Self::bit(irq).is_some() {
                        self.priority[irq] = ((value >> (lane * 8)) as u8) & 0xf0;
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
impl Default for Nvic {
    fn default() -> Self {
        Self::new()
    }
}

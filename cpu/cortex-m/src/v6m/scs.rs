//! ARMv6-M system control space.

use super::nvic::Nvic;
use super::systick::{self, SysTick};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Nmi,
    HardFault,
    SvCall,
    PendSv,
    SysTick,
    Irq(u8),
}

impl Exception {
    pub fn number(self) -> u8 {
        match self {
            Self::Nmi => 2,
            Self::HardFault => 3,
            Self::SvCall => 11,
            Self::PendSv => 14,
            Self::SysTick => 15,
            Self::Irq(n) => n + 16,
        }
    }

    pub fn from_number(n: u8) -> Option<Self> {
        match n {
            2 => Some(Self::Nmi),
            3 => Some(Self::HardFault),
            11 => Some(Self::SvCall),
            14 => Some(Self::PendSv),
            15 => Some(Self::SysTick),
            16..=47 => Some(Self::Irq(n - 16)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Scb {
    pending: u32,
    active: u32,
    scr: u32,
    svc_priority: u8,
    pendsv_priority: u8,
    systick_priority: u8,
    reset_request: bool,
}

impl Scb {
    pub fn is_pending(&self, exception: Exception) -> bool {
        self.pending & (1 << exception.number()) != 0
    }

    pub fn set_pending(&mut self, exception: Exception) {
        self.pending |= 1 << exception.number();
    }

    pub fn clear_pending(&mut self, exception: Exception) {
        self.pending &= !(1 << exception.number());
    }

    pub fn set_active(&mut self, exception: Exception) {
        self.active |= 1 << exception.number();
    }

    pub fn clear_active(&mut self, exception: Exception) {
        self.active &= !(1 << exception.number());
    }

    pub fn pending(&self) -> u32 {
        self.pending
    }

    pub fn take_sysreset_request(&mut self) -> bool {
        std::mem::take(&mut self.reset_request)
    }

    pub fn priority(&self, exception: Exception) -> i16 {
        match exception {
            Exception::Nmi => -2,
            Exception::HardFault => -1,
            Exception::SvCall => (self.svc_priority >> 6) as i16,
            Exception::PendSv => (self.pendsv_priority >> 6) as i16,
            Exception::SysTick => (self.systick_priority >> 6) as i16,
            Exception::Irq(_) => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Scs<const N: usize> {
    pub nvic: Nvic<N>,
    pub scb: Scb,
    pub systick: SysTick,
    calib: u32,
    pub ipsr: u8,
}

impl<const N: usize> std::ops::Deref for Scs<N> {
    type Target = Nvic<N>;
    fn deref(&self) -> &Self::Target {
        &self.nvic
    }
}

impl<const N: usize> std::ops::DerefMut for Scs<N> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.nvic
    }
}

impl<const N: usize> Scs<N> {
    pub fn new(reference_ticks: u64, calib: u32) -> Self {
        Self {
            nvic: Nvic::new(),
            scb: Scb::default(),
            systick: SysTick::new(reference_ticks),
            calib,
            ipsr: 0,
        }
    }

    pub fn advance(&mut self, now: u64) {
        if self.systick.advance(now) != 0 && self.systick.tickint() {
            self.scb.set_pending(Exception::SysTick);
        }
    }

    pub fn priority(&self, exception: Exception) -> i16 {
        match exception {
            Exception::Irq(n) => self.nvic.irq_priority(n) as i16,
            _ => self.scb.priority(exception),
        }
    }

    pub fn execution_priority(&self, primask: bool) -> i16 {
        let mut result = 256;
        let mut active = self.scb.active;
        while active != 0 {
            let n = active.trailing_zeros() as u8;
            if let Some(e) = Exception::from_number(n) {
                result = result.min(self.priority(e));
            }
            active &= active - 1;
        }
        let mut active = self.nvic.active();
        while active != 0 {
            let n = active.trailing_zeros() as u8;
            result = result.min(self.priority(Exception::Irq(n)));
            active &= active - 1;
        }
        if primask { result.min(0) } else { result }
    }

    fn pending_candidate(&self) -> Option<Exception> {
        let mut best = None;
        let mut pending = self.scb.pending;
        while pending != 0 {
            let n = pending.trailing_zeros() as u8;
            if let Some(e) = Exception::from_number(n)
                && best.is_none_or(|b| self.priority(e) < self.priority(b))
            {
                best = Some(e);
            }
            pending &= pending - 1;
        }
        let mut irqs = self.nvic.pending() & self.nvic.enabled() & !self.nvic.active();
        while irqs != 0 {
            let n = irqs.trailing_zeros() as u8;
            let e = Exception::Irq(n);
            if best.is_none_or(|b| self.priority(e) < self.priority(b)) {
                best = Some(e);
            }
            irqs &= irqs - 1;
        }
        best
    }

    pub fn highest_pending(&self, primask: bool) -> Option<Exception> {
        self.pending_candidate()
            .filter(|&e| self.priority(e) < self.execution_priority(primask))
    }

    pub fn highest_pending_for_wake(&self, _primask: bool) -> Option<Exception> {
        self.pending_candidate()
            .filter(|&e| self.priority(e) < self.execution_priority(false))
    }

    fn read_inner(&self, addr: u32, ipsr: u8) -> Option<u32> {
        let value = match addr {
            0xE000_ED00 => 0x410C_C601,
            0xE000_ED04 => {
                let mut v = 0;
                for (e, bit) in [
                    (Exception::Nmi, 31),
                    (Exception::PendSv, 28),
                    (Exception::SysTick, 26),
                ] {
                    if self.scb.is_pending(e) {
                        v |= 1 << bit;
                    }
                }
                if self.nvic.pending() != 0 {
                    v |= 1 << 22;
                }
                if let Some(e) = self.pending_candidate() {
                    v |= (e.number() as u32) << 12;
                }
                v | ipsr as u32
            }
            0xE000_ED08 => self.nvic.vtor(),
            0xE000_ED0C => 0xFA05_0000,
            0xE000_ED10 => self.scb.scr,
            0xE000_ED14 => 0x208,
            0xE000_ED1C => (self.scb.svc_priority as u32) << 24,
            0xE000_ED20 => {
                (self.scb.pendsv_priority as u32) << 16 | (self.scb.systick_priority as u32) << 24
            }
            0xE000_ED24 => (self.scb.pending & (1 << 11)) << 4,
            0xE000_E010..=0xE000_E01C if addr & 3 == 0 => {
                if addr == 0xE000_E01C {
                    self.calib
                } else {
                    self.systick.peek(addr - 0xE000_E000)
                }
            }
            _ => return self.nvic.read_reg(addr),
        };
        Some(value)
    }

    pub fn read(&mut self, addr: u32, now: u64) -> Option<u32> {
        self.read_with_ipsr(addr, now, self.ipsr)
    }

    pub fn read_with_ipsr(&mut self, addr: u32, now: u64, ipsr: u8) -> Option<u32> {
        self.advance(now);
        let v = self.read_inner(addr, ipsr);
        if addr == 0xE000_E010 {
            self.systick.read(systick::SYST_CSR);
        }
        v
    }

    pub fn peek(&self, addr: u32, now: u64) -> Option<u32> {
        let mut copy = self.clone();
        copy.advance(now);
        copy.read_inner(addr, copy.ipsr)
    }

    pub fn write(&mut self, addr: u32, value: u32, now: u64) -> bool {
        self.advance(now);
        match addr {
            0xE000_E010..=0xE000_E018 if addr & 3 == 0 => {
                self.systick.write(addr - 0xE000_E000, value)
            }
            0xE000_E01C => {}
            0xE000_ED04 => {
                for (set, clear, e) in [
                    (31, 0, Exception::Nmi),
                    (28, 27, Exception::PendSv),
                    (26, 25, Exception::SysTick),
                ] {
                    if value & (1 << set) != 0 {
                        self.scb.set_pending(e);
                    }
                    if clear != 0 && value & (1 << clear) != 0 {
                        self.scb.clear_pending(e);
                    }
                }
            }
            0xE000_ED08 => {
                self.nvic.write_reg(addr, value);
            }
            0xE000_ED0C => {
                if value >> 16 == 0x05FA && value & 4 != 0 {
                    self.scb.reset_request = true;
                }
            }
            // SEVONPEND and SLEEPONEXIT are stored but inert until the SoC window contract models them.
            0xE000_ED10 => self.scb.scr = value & 0x16,
            0xE000_ED1C => self.scb.svc_priority = (value >> 24) as u8 & 0xC0,
            0xE000_ED20 => {
                self.scb.pendsv_priority = (value >> 16) as u8 & 0xC0;
                self.scb.systick_priority = (value >> 24) as u8 & 0xC0;
            }
            0xE000_ED24 => {
                if value & (1 << 15) != 0 {
                    self.scb.set_pending(Exception::SvCall);
                } else {
                    self.scb.clear_pending(Exception::SvCall);
                }
            }
            _ => return self.nvic.write_reg(addr, value),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scb_registers_and_pending_fields() {
        let mut scs = Scs::<26>::new(125, 0);
        assert_eq!(scs.read(0xE000_ED00, 0), Some(0x410C_C601));
        assert_eq!(scs.read(0xE000_ED14, 0), Some(0x208));
        scs.write(0xE000_ED04, 1 << 28, 0);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 28), 1 << 28);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() >> 12 & 0x1ff, 14);
        scs.write(0xE000_ED04, 1 << 27, 0);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 28), 0);
        scs.write(0xE000_ED1C, 0xFF00_0000, 0);
        scs.write(0xE000_ED20, 0xFFFF_0000, 0);
        assert_eq!(scs.read(0xE000_ED1C, 0), Some(0xC000_0000));
        assert_eq!(scs.read(0xE000_ED20, 0), Some(0xC0C0_0000));
        scs.write(0xE000_ED0C, 4, 0);
        assert!(!scs.scb.take_sysreset_request());
        scs.write(0xE000_ED0C, 0x05FA_0004, 0);
        assert!(scs.scb.take_sysreset_request());
    }

    #[test]
    fn scb_active_irq_and_svc_state() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.ipsr = 11;
        scs.nvic.set_pending(0);
        assert_ne!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 22), 0);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() & 0x3f, 11);
        scs.write(0xE000_ED24, 1 << 15, 0);
        assert_eq!(scs.read(0xE000_ED24, 0), Some(1 << 15));
        scs.write(0xE000_ED24, 0, 0);
        assert_eq!(scs.read(0xE000_ED24, 0), Some(0));
        scs.write(0xE000_ED10, u32::MAX, 0);
        assert_eq!(scs.read(0xE000_ED10, 0), Some(0x16));
    }

    #[test]
    fn systick_lazy_counter_and_software_read() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_E014, 2, 0);
        scs.write(0xE000_E010, 7, 0);
        assert_eq!(scs.read(0xE000_E018, 1), Some(2));
        assert_eq!(scs.read(0xE000_E018, 3), Some(0));
        assert!(scs.scb.is_pending(Exception::SysTick));
        assert_ne!(scs.peek(0xE000_E010, 3).unwrap() & (1 << 16), 0);
        assert_ne!(scs.read(0xE000_E010, 3).unwrap() & (1 << 16), 0);
        assert_eq!(scs.read(0xE000_E010, 3).unwrap() & (1 << 16), 0);
        scs.write(0xE000_E010, 5, 3);
        assert!(scs.scb.is_pending(Exception::SysTick));
        scs.write(0xE000_ED04, 1 << 25, 3);
        assert!(!scs.scb.is_pending(Exception::SysTick));
        scs.systick.pause(3);
        assert_eq!(scs.read(0xE000_E018, 20), Some(0));
        scs.systick.resume(20);
        assert_eq!(scs.read(0xE000_E018, 21), Some(2));
    }

    #[test]
    fn arbitration_and_primask() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.nvic.write_reg(0xE000_E100, 1);
        scs.nvic.set_pending(0);
        scs.scb.set_pending(Exception::PendSv);
        assert_eq!(scs.highest_pending(false), Some(Exception::PendSv));
        assert_eq!(scs.highest_pending(true), None);
        assert_eq!(scs.highest_pending_for_wake(true), Some(Exception::PendSv));
        scs.scb.set_pending(Exception::Nmi);
        assert_eq!(scs.highest_pending(true), Some(Exception::Nmi));
    }

    #[test]
    fn equal_priority_prefers_system_number_and_active_priority_blocks_preemption() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.nvic.write_reg(0xE000_E100, 1);
        scs.nvic.set_pending(0);
        scs.scb.set_pending(Exception::SvCall);
        assert_eq!(scs.highest_pending(false), Some(Exception::SvCall));
        scs.scb.set_active(Exception::HardFault);
        assert_eq!(scs.execution_priority(false), -1);
        assert_eq!(scs.highest_pending(false), None);
        scs.scb.set_pending(Exception::Nmi);
        assert_eq!(scs.highest_pending(false), Some(Exception::Nmi));
    }

    #[test]
    fn external_edges_and_zero_reload() {
        let mut scs = Scs::<26>::new(4, 0);
        scs.write(0xE000_E014, 2, 0);
        scs.write(0xE000_E010, 3, 0);
        assert_eq!(scs.read(0xE000_E018, 3), Some(0));
        assert_eq!(scs.read(0xE000_E018, 4), Some(2));
        assert_eq!(scs.read(0xE000_E018, 12), Some(0));
        assert!(scs.scb.is_pending(Exception::SysTick));
        scs.write(0xE000_ED04, 1 << 25, 12);
        scs.write(0xE000_E014, 0, 12);
        scs.write(0xE000_E018, 0xFFFF_FFFF, 12);
        assert_eq!(scs.systick.next_fire(), u64::MAX);
        assert_eq!(scs.read(0xE000_E018, 100), Some(0));
        assert!(!scs.scb.is_pending(Exception::SysTick));
    }

    #[test]
    fn counter_write_clears_flag_and_value() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_E014, 1, 0);
        scs.write(0xE000_E010, 7, 0);
        scs.advance(2);
        assert_ne!(scs.peek(0xE000_E010, 2).unwrap() & (1 << 16), 0);
        scs.write(0xE000_E018, 0xFFFF_FFFF, 2);
        assert_eq!(scs.read(0xE000_E018, 2), Some(0));
        assert_eq!(scs.peek(0xE000_E010, 2).unwrap() & (1 << 16), 0);
    }
}

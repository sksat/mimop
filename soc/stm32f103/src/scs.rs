//! Cortex-M3 r1p1 system control registers (DDI 0403E B3.2, PM0056).
//! MPU and most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
use crate::nvic::Nvic;
use essiun_core::bus::BusError;
use essiun_cortex_m::v6m::systick::{self, SysTick};

// PM0056 §4.5.4 specifies 9000 counts at 9 MHz, SKEW=NOREF=0.
// HCLK/8 supplies the reference independently of the calibration (RM0008 §7.2).
const CALIB: u32 = 0x2328;
const LAST_EXCEPTION: u16 = 15 + crate::nvic::IRQ_COUNT as u16;
const BASE: u32 = 0xe000_e000;

#[cfg(test)]
mod dwt_contract {
    use super::Scs;
    #[test]
    fn cyccnt_runs_at_virtual_hclk_only_when_trace_and_counter_enabled() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(0xe000_edfc), Ok(0));
        scs.write_at(0xe000_edfc, 1 << 24, 0).unwrap();
        scs.write_at(0xe000_1004, 0, 10).unwrap();
        scs.write_at(0xe000_1000, 1, 10).unwrap();
        assert_eq!(scs.read_at(0xe000_1004, 20), Ok(10));
        scs.write_at(0xe000_1000, 0, 20).unwrap();
        assert_eq!(scs.read_at(0xe000_1004, 30), Ok(10));
        scs.write_at(0xe000_1fb0, 0xc5ac_ce55, 30).unwrap();
    }
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
/// Implemented Cortex-M3 system control registers.
pub struct Scs {
    vtor: u32,
    prigroup: u32,
    scr: u32,
    ccr: u32,
    shpr: [u32; 3],
    shcsr: u32,
    cfsr: u32,
    hfsr: u32,
    dfsr: u32,
    // Cortex-M3 implements MMFAR and BFAR as one physical register, so MMARVALID
    // and BFARVALID are mutually exclusive (ARMv7-M ARM B3.2.17–18,
    // Cortex-M3 DGUG §4.3.13–14).
    #[serde(rename = "mmfar")]
    fault_address: u32,
    // ACTLR.DISMCYCINT, DISDEFWBUF and DISFOLD are stored only. Instruction
    // timing has no pipeline, folding or deferred stores (PM0056 §4).
    actlr: u32,
    demcr: u32,
    dwt_ctrl: u32,
    dwt_cycle_base: u32,
    dwt_cycle_tick: u64,
    #[serde(skip)]
    unsupported: Option<&'static str>,
    pendsv: bool,
    pendst: bool,
    nmi_pending: bool,
    vectactive: u16,
    nmi_active: bool,
    hardfault_active: bool,
    /// Share external IRQ state with the exception driver.
    pub nvic: Nvic,
    reset_request: bool,
    systick: SysTick,
}
/// Side-effect-free flags needed by system snapshots.
pub struct ScsFlags {
    /// PendSV request at the captured boundary.
    pub pendsv: bool,
    /// SysTick request at the captured boundary.
    pub pendst: bool,
    /// NMI request at the captured boundary.
    pub nmi_pending: bool,
    /// NMI handler occupancy at the captured boundary.
    pub nmi_active: bool,
    /// HardFault handler occupancy at the captured boundary.
    pub hardfault_active: bool,
    /// Software reset request at the captured boundary.
    pub reset_request: bool,
    /// Unsupported access requiring a deterministic halt.
    pub unsupported_request: Option<&'static str>,
}
impl Scs {
    pub(crate) fn has_unsupported_state(&self) -> bool {
        self.unsupported.is_some()
    }
    pub(crate) fn has_control_request(&self) -> bool {
        self.reset_request || self.unsupported.is_some()
    }
    pub(crate) fn scr(&self) -> u32 {
        self.scr
    }
    pub(crate) fn raw_pending(&self, n: u16) -> bool {
        match n {
            2 => self.nmi_pending,
            4 => self.shcsr & (1 << 13) != 0,
            5 => self.shcsr & (1 << 14) != 0,
            6 => self.shcsr & (1 << 12) != 0,
            11 => self.shcsr & (1 << 15) != 0,
            14 => self.pendsv,
            15 => self.pendst,
            _ => false,
        }
    }
    /// Create reset system control state.
    pub fn new() -> Self {
        Self {
            vtor: 0,
            prigroup: 0,
            scr: 0,
            ccr: 0,
            shpr: [0; 3],
            shcsr: 0,
            cfsr: 0,
            hfsr: 0,
            dfsr: 0,
            fault_address: 0,
            actlr: 0,
            demcr: 0,
            dwt_ctrl: 0,
            dwt_cycle_base: 0,
            dwt_cycle_tick: 0,
            unsupported: None,
            pendsv: false,
            pendst: false,
            nmi_pending: false,
            vectactive: 0,
            nmi_active: false,
            hardfault_active: false,
            nvic: Nvic::new(),
            reset_request: false,
            systick: SysTick::new(8),
        }
    }
    /// Reset the lazy timer at the current virtual tick.
    pub(crate) fn reset_at(&mut self, now: u64) {
        *self = Self::new();
        self.systick.advance(now);
    }
    /// Next SysTick transition that would require exception delivery.
    pub(crate) fn systick_deadline(&self) -> u64 {
        if self.systick.tickint() {
            self.systick.next_fire()
        } else {
            systick::NEVER
        }
    }
    /// Side-effect-free timer view at a virtual tick.
    pub(crate) fn systick_at(&self, now: u64) -> SysTick {
        self.systick.view_at(now).0
    }
    /// Read a SysTick register at the CPU access tick.
    pub(crate) fn read_at(&mut self, address: u32, now: u64) -> Result<u32, BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.advance(now);
            return Ok(if offset == systick::SYST_CALIB {
                CALIB
            } else {
                self.systick.read(offset)
            });
        }
        if address == 0xe000_1004 {
            return Ok(self.dwt_cycle_base.wrapping_add(
                if self.dwt_ctrl & 1 != 0 && self.demcr & (1 << 24) != 0 {
                    now.wrapping_sub(self.dwt_cycle_tick) as u32
                } else {
                    0
                },
            ));
        }
        self.read(address)
    }
    /// Write a SysTick register at the CPU access tick.
    pub(crate) fn write_at(&mut self, address: u32, value: u32, now: u64) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.write_on_tick(offset, value, now);
            return Ok(());
        }
        if matches!(address, 0xe000_1000 | 0xe000_1004 | 0xe000_edfc) {
            let current = self.read_at(0xe000_1004, now)?;
            self.dwt_cycle_base = if address == 0xe000_1004 {
                value
            } else {
                current
            };
            self.dwt_cycle_tick = now;
            match address {
                0xe000_1000 => self.dwt_ctrl = value & 1,
                0xe000_edfc => self.demcr = value & (1 << 24),
                _ => {}
            }
            return Ok(());
        }
        self.write(address, value)
    }
    /// Latch SysTick exceptions due at the virtual-time boundary.
    pub(crate) fn consume_systick(&mut self, now: u64) {
        while self.systick_deadline() <= now {
            self.systick.advance(self.systick_deadline());
            self.pendst = true;
        }
    }
    /// Supply the configured exception priority for arbitration.
    pub(crate) fn priority(&self, n: u16) -> i16 {
        match n {
            2 => -2,
            3 => -1,
            4..=6 => ((self.shpr[0] >> (8 * (n - 4))) & 0xf0) as i16,
            11 => ((self.shpr[1] >> 24) & 0xf0) as i16,
            14..=15 => ((self.shpr[2] >> (16 + 8 * (n - 14))) & 0xf0) as i16,
            16..=LAST_EXCEPTION => self.nvic.priority((n - 16) as usize) as i16,
            _ => 256,
        }
    }
    /// Apply AIRCR priority grouping before preemption comparison.
    pub(crate) fn group_priority(&self, priority: i16) -> i16 {
        if priority < 0 {
            return priority;
        }
        let sub_bits = (self.prigroup >> 8).saturating_sub(3).min(4);
        priority & !((1 << (sub_bits + 4)) - 1)
    }
    /// Report deliverable pending state for one exception.
    pub(crate) fn pending(&self, n: u16) -> bool {
        match n {
            2 => self.nmi_pending,
            4 => self.shcsr & (1 << 13 | 1 << 16) == (1 << 13 | 1 << 16),
            5 => self.shcsr & (1 << 14 | 1 << 17) == (1 << 14 | 1 << 17),
            6 => self.shcsr & (1 << 12 | 1 << 18) == (1 << 12 | 1 << 18),
            11 => self.shcsr & (1 << 15) != 0,
            14 => self.pendsv,
            15 => self.pendst,
            16..=LAST_EXCEPTION => {
                self.nvic.is_pending((n - 16) as usize) && self.nvic.is_enabled((n - 16) as usize)
            }
            _ => false,
        }
    }
    /// Report whether any exception can enter arbitration at this boundary.
    pub(crate) fn any_pending(&self) -> bool {
        self.nmi_pending
            || self.pendsv
            || self.pendst
            || self.shcsr & (1 << 15) != 0
            || self.shcsr & (1 << 13 | 1 << 16) == (1 << 13 | 1 << 16)
            || self.shcsr & (1 << 14 | 1 << 17) == (1 << 14 | 1 << 17)
            || self.shcsr & (1 << 12 | 1 << 18) == (1 << 12 | 1 << 18)
            || self.nvic.any_pending_enabled()
    }
    /// Iterate system and external exceptions eligible for arbitration.
    pub(crate) fn pending_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        [2, 4, 5, 6, 11, 14, 15]
            .into_iter()
            .filter(|&n| self.pending(n))
            .chain(self.nvic.pending_enabled_exceptions())
    }
    /// Iterate active system and external exceptions.
    pub(crate) fn active_exceptions(&self) -> impl Iterator<Item = u16> + '_ {
        [2, 3, 4, 5, 6, 11, 14, 15]
            .into_iter()
            .filter(|&n| self.active(n))
            .chain(self.nvic.active_exceptions())
    }
    /// Consume an exception request on entry.
    pub(crate) fn clear_pending(&mut self, n: u16) {
        match n {
            2 => self.nmi_pending = false,
            4 => self.shcsr &= !(1 << 13),
            5 => self.shcsr &= !(1 << 14),
            6 => self.shcsr &= !(1 << 12),
            11 => self.shcsr &= !(1 << 15),
            14 => self.pendsv = false,
            15 => self.pendst = false,
            16..=LAST_EXCEPTION => self.nvic.clear_pending((n - 16) as usize),
            _ => {}
        }
    }
    /// Report handler occupancy for return integrity checks.
    pub(crate) fn active(&self, n: u16) -> bool {
        match n {
            2 => self.nmi_active,
            3 => self.hardfault_active,
            4 => self.shcsr & 1 != 0,
            5 => self.shcsr & 2 != 0,
            6 => self.shcsr & 8 != 0,
            11 => self.shcsr & (1 << 7) != 0,
            14 => self.shcsr & (1 << 10) != 0,
            15 => self.shcsr & (1 << 11) != 0,
            16..=LAST_EXCEPTION => self.nvic.is_active((n - 16) as usize),
            _ => false,
        }
    }
    /// Count nested handlers for exception return validation.
    pub(crate) fn active_count(&self) -> u32 {
        u32::from(self.nmi_active)
            + u32::from(self.hardfault_active)
            + (self.shcsr & 0x0000_0d8b).count_ones()
            + self.nvic.active_count()
    }
    /// Supply the vector table base for exception entry.
    pub(crate) fn vtor(&self) -> u32 {
        self.vtor
    }
    /// Supply exception return configuration.
    pub(crate) fn ccr(&self) -> u32 {
        self.ccr
    }
    /// Check whether a configurable fault can preempt.
    pub(crate) fn fault_enabled(&self, n: u16) -> bool {
        self.shcsr
            & (1 << match n {
                4 => 16,
                5 => 17,
                6 => 18,
                _ => return false,
            })
            != 0
    }
    /// Preserve precise fault status for guest software.
    pub(crate) fn latch_fault(&mut self, cfsr: u32, bfar: Option<u32>, forced: bool) {
        self.cfsr |= cfsr;
        if let Some(address) = bfar {
            self.fault_address = address;
            self.cfsr &= !(1 << 7);
            self.cfsr |= 1 << 15;
        }
        if forced {
            self.hfsr |= 1 << 30;
        }
    }
    /// Record a vector fetch fault for HardFault diagnosis.
    pub(crate) fn latch_vecttbl(&mut self) {
        self.hfsr |= 1 << 1;
    }
    pub(crate) fn stkalign(&self) -> bool {
        self.ccr & (1 << 9) != 0
    }
    /// Consume a pending deterministic unsupported-operation halt.
    pub fn take_unsupported(&mut self) -> Option<&'static str> {
        self.unsupported.take()
    }
    /// Apply the CCR permission gate to software IRQ pending.
    pub fn usersetmpend(&self) -> bool {
        self.ccr & 2 != 0
    }
    /// The CPU owns IPSR; the exception driver supplies its value at entry/return.
    pub fn set_vectactive(&mut self, exception: u16) {
        self.vectactive = exception;
    }
    /// Keep SHCSR handler occupancy synchronized with entry and return.
    pub fn set_system_active(&mut self, exception: u16, active: bool) {
        let bit = match exception {
            4 => 0,
            5 => 1,
            6 => 3,
            11 => 7,
            12 => 8,
            14 => 10,
            15 => 11,
            _ => 32,
        };
        if bit < 32 {
            if active {
                self.shcsr |= 1 << bit;
            } else {
                self.shcsr &= !(1 << bit);
            }
        }
        if exception == 2 {
            self.nmi_active = active;
        }
        if exception == 3 {
            self.hardfault_active = active;
        }
    }
    fn icsr(&self) -> u32 {
        let active_count = u32::from(self.nmi_active)
            + u32::from(self.hardfault_active)
            + (self.shcsr & 0x0000_0d8b).count_ones()
            + self.nvic.active_count();
        let mut pending = Vec::new();
        if self.nmi_pending {
            pending.push((0u8, 2u32));
        }
        for (pending_bit, enabled_bit, exception, priority) in [
            (13, 16, 4, self.shpr[0] as u8),
            (14, 17, 5, (self.shpr[0] >> 8) as u8),
            (12, 18, 6, (self.shpr[0] >> 16) as u8),
            (15, 15, 11, (self.shpr[1] >> 24) as u8),
        ] {
            if self.shcsr & (1 << pending_bit) != 0
                && (exception == 11 || self.shcsr & (1 << enabled_bit) != 0)
            {
                pending.push((priority, exception));
            }
        }
        if self.pendsv {
            pending.push(((self.shpr[2] >> 16) as u8, 14));
        }
        if self.pendst {
            pending.push(((self.shpr[2] >> 24) as u8, 15));
        }
        if let Some((irq, prio)) = self.nvic.highest_pending_enabled() {
            pending.push((prio, irq as u32 + 16));
        }
        let vectpending = pending
            .into_iter()
            .min_by_key(|&(prio, exc)| (prio, exc))
            .map_or(0, |(_, exc)| exc);
        u32::from(self.vectactive)
            | (u32::from(active_count <= 1) << 11)
            | (vectpending << 12)
            | (u32::from(self.nvic.any_pending()) << 22)
            | (u32::from(self.pendst) << 26)
            | (u32::from(self.pendsv) << 28)
            | (u32::from(self.nmi_pending) << 31)
    }
    /// Capture flags that have no MMIO read side effects.
    pub fn snapshot_flags(&self) -> ScsFlags {
        ScsFlags {
            pendsv: self.pendsv,
            pendst: self.pendst,
            nmi_pending: self.nmi_pending,
            nmi_active: self.nmi_active,
            hardfault_active: self.hardfault_active,
            reset_request: self.reset_request,
            unsupported_request: self.unsupported,
        }
    }
    /// Consume a system reset request.
    pub fn take_reset_request(&mut self) -> bool {
        std::mem::take(&mut self.reset_request)
    }
    /// Read a word system register.
    pub fn read(&self, address: u32) -> Result<u32, BusError> {
        let offset = address.wrapping_sub(BASE);
        let v = match offset {
            0xdfc => self.demcr,
            0x010..=0x01c if offset & 3 == 0 => {
                if offset == systick::SYST_CALIB {
                    CALIB
                } else {
                    self.systick.peek(offset)
                }
            }
            0x004 => 1, // ICTR encodes the number of 32-IRQ groups minus one.
            0x008 => self.actlr,
            0xd00 => 0x411f_c231,
            0xd04 => self.icsr(),
            0xd08 => self.vtor,
            0xd0c => 0xfa05_0000 | self.prigroup,
            0xd10 => self.scr,
            0xd14 => self.ccr,
            0xd18..=0xd20 if offset & 3 == 0 => self.shpr[((offset - 0xd18) / 4) as usize],
            0xd24 => self.shcsr,
            0xd28 => self.cfsr,
            0xd2c => self.hfsr,
            0xd30 => self.dfsr,
            0xd34 => self.fault_address,
            0xd38 => self.fault_address,
            0xd3c => 0,
            // No MPU on medium-density F103 (DDI 0403E B3.5.5, DREGION=0).
            0xd90..=0xdb8 if offset & 3 == 0 => 0,
            // Treat unimplemented SCB floating-point registers as RAZ/WI.
            0xd88 | 0xf34 | 0xf38 | 0xf3c | 0xf40 | 0xf44 | 0xf48 => 0,
            // DWT sits outside the SCS window; its arms stay last so SCS accesses skip them.
            _ if address == 0xe000_1fb0 => 0,
            _ if address == 0xe000_1000 => self.dwt_ctrl,
            _ if address == 0xe000_1004 => self.dwt_cycle_base,
            _ => return Err(BusError::Unmapped { address }),
        };
        Ok(v)
    }
    /// Write a word system register.
    pub fn write(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        match offset {
            0xdfc => self.demcr = value & (1 << 24),
            0xd04 => {
                if value & (1 << 28) != 0 {
                    self.pendsv = true;
                }
                if value & (1 << 27) != 0 {
                    self.pendsv = false;
                }
                if value & (1 << 26) != 0 {
                    self.pendst = true;
                }
                if value & (1 << 25) != 0 {
                    self.pendst = false;
                }
                if value & (1 << 31) != 0 {
                    self.nmi_pending = true;
                }
            }
            // PM0056 §4.4.4 and STM32F103.svd include TBLBASE in bits 29:9.
            0xd08 => self.vtor = value & 0x3fff_fe00,
            0xd0c => {
                if value >> 16 == 0x05fa {
                    if value & 3 != 0 {
                        self.unsupported = Some("unsupported: AIRCR debug reset");
                    }
                    self.prigroup = value & 0x700;
                    self.reset_request |= value & (1 << 2) != 0;
                }
            }
            0xd10 => self.scr = value & 0x16,
            0xd14 => {
                if value & (1 << 8) != 0 {
                    self.unsupported = Some("unsupported: CCR.BFHFNMIGN=1");
                }
                self.ccr = value & 0x31b;
            }
            0xd18..=0xd20 if offset & 3 == 0 => {
                self.shpr[((offset - 0xd18) / 4) as usize] = value
                    & match offset {
                        0xd18 => 0x00f0_f0f0,
                        0xd1c => 0xf000_0000,
                        _ => 0xf0f0_0000,
                    }
            }
            // Active bits are architecturally read/write so an RTOS can restore
            // a saved context; keeping the stack consistent is software's job
            // (DDI 0403E B3.2.13, PM0056 4.4.9).
            0xd24 => self.shcsr = value & 0x0007_fd8b,
            0xd28 => self.cfsr &= !value,
            0xd2c => self.hfsr &= !value,
            0xd30 => self.dfsr &= !value,
            0xd34 => self.fault_address = value,
            0xd38 => self.fault_address = value,
            0x008 => self.actlr = value & 7,
            _ if address == 0xe000_1fb0 => {}
            _ if address == 0xe000_1000 => self.dwt_ctrl = value & 1,
            _ if address == 0xe000_1004 => self.dwt_cycle_base = value,
            _ => {
                self.read(address)?;
                return Ok(());
            }
        }
        Ok(())
    }
    /// Read a supported sub-register lane.
    pub fn read_lane(&self, address: u32, bytes: u32) -> Result<u32, BusError> {
        let base = address & !3;
        if !((0xe000_ed18..0xe000_ed24).contains(&base) || base == 0xe000_ed28)
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        Ok((self.read(base)? >> ((address & 3) * 8)) & (u32::MAX >> (32 - bytes * 8)))
    }
    /// Write a supported sub-register lane.
    pub fn write_lane(&mut self, address: u32, bytes: u32, value: u32) -> Result<(), BusError> {
        let base = address & !3;
        if !((0xe000_ed18..0xe000_ed24).contains(&base) || base == 0xe000_ed28)
            || (address & 3) + bytes > 4
        {
            return Err(BusError::Unmapped { address });
        }
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - bytes * 8)) << shift;
        if base == 0xe000_ed28 {
            self.write(base, (value << shift) & mask)
        } else {
            self.write(base, (self.read(base)? & !mask) | ((value << shift) & mask))
        }
    }
}
impl Default for Scs {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_gate_requires_enabled_irq_or_deliverable_system_exception() {
        let mut scs = Scs::new();
        assert!(!scs.any_pending());
        scs.nvic.set_pending(0);
        assert!(!scs.any_pending());
        scs.nvic.write(0xe000_e100, 1).unwrap();
        assert!(scs.any_pending());
        scs.nvic.clear_pending(0);
        scs.write(0xe000_ed24, 1 << 13).unwrap();
        assert!(!scs.any_pending());
        scs.write(0xe000_ed24, 1 << 13 | 1 << 16).unwrap();
        assert!(scs.any_pending());
    }
    #[test]
    fn mmfar_and_bfar_are_one_physical_register() {
        const MMFAR: u32 = 0xe000_ed34;
        const BFAR: u32 = 0xe000_ed38;
        const MMARVALID: u32 = 1 << 7;
        const BFARVALID: u32 = 1 << 15;

        let mut scs = Scs::new();
        scs.write(BFAR, 0x2000_0010).unwrap();
        assert_eq!(scs.read(MMFAR), Ok(0x2000_0010));
        scs.write(MMFAR, 0x2000_0020).unwrap();
        assert_eq!(scs.read(BFAR), Ok(0x2000_0020));

        scs.cfsr = MMARVALID;
        let addr = 0x2000_0030;
        scs.latch_fault(0, Some(addr), false);
        assert_eq!(scs.cfsr & (MMARVALID | BFARVALID), BFARVALID);
        assert_eq!(scs.read(MMFAR), Ok(addr));
        assert_eq!(scs.read(BFAR), Ok(addr));
    }
    #[test]
    fn shcsr_active_bits_support_context_restore_writes() {
        let mut scs = Scs::new();
        scs.write(0xe000_ed24, 0x0000_0d8b).unwrap();
        assert_eq!(scs.read(0xe000_ed24), Ok(0x0000_0d8b));
        scs.write(0xe000_ed24, 0).unwrap();
        assert_eq!(scs.read(0xe000_ed24), Ok(0));
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    #[test]
    fn cfsr_lanes_are_independent_w1c() {
        let mut scs = Scs::new();
        scs.cfsr = 0x1234_5678;
        assert_eq!(scs.read_lane(0xe000_ed28, 1), Ok(0x78));
        assert_eq!(scs.read_lane(0xe000_ed29, 1), Ok(0x56));
        assert_eq!(scs.read_lane(0xe000_ed2a, 2), Ok(0x1234));
        scs.write_lane(0xe000_ed29, 1, 0x12).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x1234_4478));
        scs.write_lane(0xe000_ed2a, 2, 0x1204).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x0030_4478));
    }
}

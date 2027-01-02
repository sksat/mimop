//! System Control Space registers of the Armv8-M Security Extension
//! (DDI0553, D1.2): the Non-secure bank, and the registers and bits that only
//! Secure code can use.
//!
//! The fields of [`Scs`] itself are the Secure bank, so that a core without
//! the extension, or one that runs only Secure code, uses them directly.

use super::*;
use crate::nvic::IrqMask;
use crate::systick::SysTick;
use mimop_cortex_m::v7m::security::{SecureFaultCause, SecurityContext};

/// Marks a Non-secure exception in [`Scs::active_stack`].
pub const NON_SECURE_EXCEPTION: u16 = 0x8000;

const SECURE_FAULT: u16 = 7;

/// AIRCR.PRIS, AIRCR.BFHFNMINS and AIRCR.SYSRESETREQS.
const AIRCR_SECURE: u32 = aircr::PRIS | aircr::BFHFNMINS | aircr::SYSRESETREQS;
pub mod aircr {
    pub const PRIS: u32 = 1 << 14;
    pub const BFHFNMINS: u32 = 1 << 13;
    pub const SYSRESETREQS: u32 = 1 << 3;
}

/// Coprocessors whose access NSACR can grant: CP0, CP4, CP5, CP7 and the FPU.
const NSACR_IMPLEMENTED: u32 = 0x0CB1;

const SHCSR_SECURE: u32 = shcsr::SECUREFAULTENA | shcsr::SECUREFAULTPENDED;
/// The SHCSR bits of BusFault and NMI, which have one instance each.
const SHCSR_BUSFAULT: u32 =
    shcsr::BUSFAULTACT | shcsr::BUSFAULTPENDED | shcsr::BUSFAULTENA | shcsr::NMIACT;

/// The FPCCR bits that each security state has for itself.
const FPCCR_BANKED: u32 = fpccr::ASPEN
    | fpccr::LSPACT
    | fpccr::USER
    | fpccr::THREAD
    | fpccr::MMRDY
    | fpccr::SPLIMVIOL
    | fpccr::UFRDY;
/// The shared FPCCR bits that only Secure code sees.
const FPCCR_SECURE: u32 = fpccr::S | fpccr::SFRDY | fpccr::TS | fpccr::CLRONRETS | fpccr::LSPENS;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScsSecurity {
    pub sau: crate::security::Sau,
    /// The state the core is in. [`Scs::ns_mpu`] belongs to the other one.
    pub(crate) context: SecurityContext,
    /// The Non-secure bank. Registers that are not banked stay at reset.
    pub(crate) ns: Scs,
    /// PRIS, BFHFNMINS and SYSRESETREQS.
    aircr: u32,
    nsacr: u32,
    /// Priority byte of SecureFault (SHPR1.PRI_7).
    secure_fault_priority: u8,
    /// SHCSR.SECUREFAULTENA and SHCSR.SECUREFAULTPENDED.
    shcsr: u32,
    /// SHCSR.HARDFAULTPENDED: Secure, then Non-secure.
    hard_fault_pending: [bool; 2],
}

impl Default for ScsSecurity {
    fn default() -> Self {
        Self {
            sau: Default::default(),
            context: SecurityContext::default(),
            ns: Scs::one_state(),
            aircr: 0,
            nsacr: 0,
            secure_fault_priority: 0,
            shcsr: 0,
            hard_fault_pending: [false; 2],
        }
    }
}

impl ScsSecurity {
    /// Whether an exception that exists only with the extension is pending.
    #[inline(always)]
    pub(super) fn any_pending(&self) -> bool {
        self.ns.pending_in_state()
            | (self.shcsr & shcsr::SECUREFAULTPENDED != 0)
            | self.hard_fault_pending[0]
            | self.hard_fault_pending[1]
    }

    pub(crate) fn bus_faults_are_non_secure(&self) -> bool {
        self.aircr & aircr::BFHFNMINS != 0
    }
}

impl Scs {
    /// Add the Security Extension, at its reset state, to a Secure bank.
    pub(super) fn enable_security(&mut self) {
        self.security = Some(Box::default());
        self.ns_mpu = crate::mpu::Mpu::new();
        self.fpccr |= fpccr::S;
    }

    #[inline(always)]
    pub fn security_enabled(&self) -> bool {
        self.security.is_some()
    }

    /// Whether the core is in Non-secure state.
    #[inline(always)]
    pub fn non_secure(&self) -> bool {
        self.security.as_ref().is_some_and(|s| s.context.non_secure)
    }

    /// Take over the security state of the core. `mpu` is the MPU that checks
    /// its accesses.
    pub(crate) fn follow_security_state(
        &mut self,
        context: SecurityContext,
        mpu: &mut crate::mpu::Mpu,
    ) {
        let Some(security) = &mut self.security else {
            return;
        };
        if security.context.non_secure != context.non_secure {
            std::mem::swap(mpu, &mut self.ns_mpu);
        }
        security.context = context;
    }

    /// The interrupt masks of both states, Secure first, from those of the
    /// current one.
    pub(crate) fn interrupt_masks(&self, current: IrqMask) -> [IrqMask; 2] {
        let Some(security) = &self.security else {
            return [current, IrqMask::default()];
        };
        let other = IrqMask {
            primask: security.context.other_primask,
            basepri: security.context.other_basepri,
            faultmask: security.context.other_faultmask,
        };
        if security.context.non_secure {
            [other, current]
        } else {
            [current, other]
        }
    }

    /// The registers of one security state.
    pub(crate) fn bank(&self, non_secure: bool) -> &Scs {
        match &self.security {
            Some(security) if non_secure => &security.ns,
            _ => self,
        }
    }

    pub(crate) fn bank_mut(&mut self, non_secure: bool) -> &mut Scs {
        if !non_secure || self.security.is_none() {
            return self;
        }
        self.unchecked = Unchecked(true);
        &mut self.security.as_mut().unwrap().ns
    }

    /// AIRCR.PRIS: Non-secure priorities are moved below the Secure ones.
    pub(crate) fn prioritises_secure(&self) -> bool {
        self.security
            .as_ref()
            .is_some_and(|s| s.aircr & aircr::PRIS != 0)
    }

    /// AIRCR.BFHFNMINS: BusFault and NMI target Non-secure state, and there
    /// is a Non-secure HardFault.
    pub(crate) fn bus_faults_are_non_secure(&self) -> bool {
        self.security
            .as_ref()
            .is_some_and(|s| s.bus_faults_are_non_secure())
    }

    /// Whether NSACR lets Non-secure code use coprocessor `number`.
    pub(crate) fn nsacr_grants(&self, number: u8) -> bool {
        self.security
            .as_ref()
            .is_some_and(|s| s.nsacr & 1 << number != 0)
    }

    pub(crate) fn latch_secure_fault(&mut self, cause: SecureFaultCause) {
        if let Some(security) = &mut self.security {
            security.sau.latch(cause);
        }
    }

    pub(crate) fn secure_fault_priority(&self) -> u8 {
        self.security
            .as_ref()
            .map_or(0, |s| s.secure_fault_priority)
    }

    pub(crate) fn secure_fault_bit(&self, bit: u32) -> bool {
        self.security.as_ref().is_some_and(|s| s.shcsr & bit != 0)
    }

    pub(crate) fn set_secure_fault_pending(&mut self, value: bool) {
        self.unchecked = Unchecked(true);
        if let Some(security) = &mut self.security {
            if value {
                security.shcsr |= shcsr::SECUREFAULTPENDED;
            } else {
                security.shcsr &= !shcsr::SECUREFAULTPENDED;
            }
        }
    }

    pub(crate) fn hard_fault_pending(&self, non_secure: bool) -> bool {
        self.security
            .as_ref()
            .is_some_and(|s| s.hard_fault_pending[usize::from(non_secure)])
    }

    pub(crate) fn set_hard_fault_pending(&mut self, non_secure: bool, value: bool) {
        self.unchecked = Unchecked(true);
        if let Some(security) = &mut self.security {
            security.hard_fault_pending[usize::from(non_secure)] = value;
        }
    }

    /// Whether the exception is active for this security state.
    pub(crate) fn is_active_for(&self, number: u16, non_secure: bool) -> bool {
        self.active
            .contains(&(number | if non_secure { NON_SECURE_EXCEPTION } else { 0 }))
    }

    /// Remove the innermost activation of the exception.
    pub(crate) fn deactivate(&mut self, number: u16, non_secure: bool) {
        let entry = number | if non_secure { NON_SECURE_EXCEPTION } else { 0 };
        if let Some(index) = self.active.iter().rposition(|&n| n == entry) {
            self.active.remove(index);
        }
    }

    /// Pend or unpend the PendSV of one security state.
    pub(crate) fn set_pendsv_for(&mut self, non_secure: bool, value: bool) {
        if !non_secure || self.security.is_none() {
            return self.set_pendsv(value);
        }
        let inactive = !self.is_active_for(14, true);
        let ns = self.bank_mut(true);
        ns.pend_edge |= value && !ns.pendsv_set && inactive;
        ns.pendsv_set = value;
    }

    /// Pend or unpend the SysTick of one security state.
    pub(crate) fn set_pendst_for(&mut self, non_secure: bool, value: bool) {
        if !non_secure || self.security.is_none() {
            return self.set_pendst(value);
        }
        let inactive = !self.is_active_for(15, true);
        let ns = self.bank_mut(true);
        ns.pend_edge |= value && !ns.pendst_set && inactive;
        ns.pendst_set = value;
    }

    fn ns_systick_advance(&mut self, now: u64) {
        let Some(security) = &mut self.security else {
            return;
        };
        if security.ns.systick.advance(now) > 0 && security.ns.systick.tickint() {
            self.set_pendst_for(true, true);
        }
    }

    /// [`Self::systick_read`] for the Non-secure SysTick.
    pub(crate) fn ns_systick_read(&mut self, offset: u32, now: u64) -> u32 {
        self.ns_systick_advance(now);
        self.bank_mut(true).systick.read(offset)
    }

    /// [`Self::systick_write`] for the Non-secure SysTick.
    pub(crate) fn ns_systick_write(&mut self, offset: u32, value: u32, now: u64) {
        self.ns_systick_advance(now);
        self.bank_mut(true).systick.write(offset, value);
    }

    /// The SysTick of each security state.
    pub(crate) fn for_each_systick(&mut self, mut visit: impl FnMut(&mut SysTick)) {
        visit(&mut self.systick);
        if let Some(security) = &mut self.security {
            visit(&mut security.ns.systick);
        }
    }

    /// The tick of the next SysTick event of either state.
    #[inline(always)]
    pub(crate) fn next_systick(&self) -> u64 {
        let due = self.systick.next_fire();
        match &self.security {
            Some(security) => due.min(security.ns.systick.next_fire()),
            None => due,
        }
    }

    pub(crate) fn systick_due(&self, reference_stopped: bool) -> u64 {
        let due = self.systick.running_due(reference_stopped);
        match &self.security {
            Some(security) => due.min(security.ns.systick.running_due(reference_stopped)),
            None => due,
        }
    }

    /// Advance the SysTick of both states.
    pub(crate) fn systicks_advance(&mut self, now: u64) {
        self.systick_advance(now);
        self.ns_systick_advance(now);
    }

    /// FPCCR.S: which state the floating-point registers belong to.
    pub(crate) fn set_fp_owner(&mut self, secure: bool) {
        if secure {
            self.fpccr |= fpccr::S;
        } else {
            self.fpccr &= !fpccr::S;
        }
    }

    /// Record a deferred save (UpdateFPCCR): `shared` and `banked` are the
    /// FPCCR bits of those kinds, `usage` is UFRDY for each state.
    pub(crate) fn record_lazy_fp(
        &mut self,
        owner_secure: bool,
        area: u32,
        shared: u32,
        banked: u32,
        usage: [bool; 2],
    ) {
        const SHARED: u32 = fpccr::S | fpccr::HFRDY | fpccr::BFRDY | fpccr::SFRDY | fpccr::MONRDY;
        const BANKED: u32 =
            fpccr::LSPACT | fpccr::USER | fpccr::THREAD | fpccr::MMRDY | fpccr::SPLIMVIOL;
        for (non_secure, ready) in [false, true].into_iter().zip(usage) {
            let bank = self.bank_mut(non_secure);
            bank.fpccr = bank.fpccr & !fpccr::UFRDY | if ready { fpccr::UFRDY } else { 0 };
        }
        let bank = self.bank_mut(!owner_secure);
        bank.fpcar = area & FPCAR_MASK;
        bank.fpccr = bank.fpccr & !BANKED | banked;
        self.fpccr = self.fpccr & !SHARED | shared;
    }

    /// FPCCR as ExecuteFPCheck needs it. LSPACT is also set while the
    /// registers belong to the other state, because the next FP instruction
    /// has to take them over.
    #[inline(always)]
    pub(crate) fn effective_fpccr(&self) -> u32 {
        // Secure code with its own registers, by far the most frequent case.
        if self.fpccr & fpccr::S != 0 && !self.non_secure() {
            return self.fpccr;
        }
        self.effective_fpccr_of_two_states()
    }

    fn effective_fpccr_of_two_states(&self) -> u32 {
        let non_secure = self.non_secure();
        let owner_secure = self.fpccr & fpccr::S != 0;
        let pending =
            owner_secure == non_secure || self.bank(!owner_secure).fpccr & fpccr::LSPACT != 0;
        let view = if non_secure {
            self.ns_read(OFFSET_FPCCR)
        } else {
            self.fpccr
        };
        view & !fpccr::LSPACT | if pending { fpccr::LSPACT } else { 0 }
    }

    /// The coprocessor access that the current state has: CPACR, with NSACR
    /// for Non-secure state.
    #[inline(always)]
    pub(crate) fn effective_cpacr(&self) -> u32 {
        match &self.security {
            Some(security) if security.context.non_secure => Self::non_secure_cpacr(security),
            _ => self.cpacr,
        }
    }

    fn non_secure_cpacr(security: &ScsSecurity) -> u32 {
        (0..16)
            .filter(|number| security.nsacr & 1 << number == 0)
            .fold(security.ns.cpacr, |access, number| {
                access & !(3 << (number * 2))
            })
    }

    /// Whether a data access of the core has the Non-secure attribute.
    #[inline(always)]
    pub(crate) fn addresses_non_secure(&self, address: u32) -> bool {
        self.restricts_accesses()
            && self.security.as_ref().is_some_and(|s| {
                let state = s.context.non_secure;
                s.sau.attribute_for(address, false, state).attribute
                    == crate::security::Attribute::NonSecure
            })
    }

    pub(crate) fn nsacr(&self) -> u32 {
        self.security.as_ref().map_or(0, |s| s.nsacr)
    }

    /// Whether the CPU can be refused more than its MPU refuses: it is in
    /// Non-secure state, or there is memory that Secure state cannot execute.
    #[inline(always)]
    pub(crate) fn restricts_accesses(&self) -> bool {
        self.security
            .as_ref()
            .is_some_and(|s| s.context.non_secure || s.sau.has_non_secure_code())
    }

    /// SCR.SLEEPONEXIT of the state an exception returned to.
    pub(crate) fn sleeps_on_exit(&self) -> bool {
        self.bank(self.non_secure()).scr & scr::SLEEPONEXIT != 0
    }

    /// Take the pend edges of both states, and tell whether an edge happened
    /// in a state whose SCR.SEVONPEND is set.
    pub(crate) fn take_pend_event(&mut self, irq_edges: [bool; 2]) -> bool {
        let mut event = false;
        for (non_secure, irq) in [false, true].into_iter().zip(irq_edges) {
            if non_secure && self.security.is_none() {
                break;
            }
            let bank = self.bank_mut(non_secure);
            event |= (bank.take_pend_edge() | irq) && bank.scr & scr::SEVONPEND != 0;
        }
        event
    }

    /// The SHCSR.*ACT bits of one security state.
    pub(super) fn active_bits(&self, non_secure: bool) -> u32 {
        let mut bits = 0;
        for &entry in &self.active {
            if (entry & NON_SECURE_EXCEPTION != 0) != non_secure {
                continue;
            }
            bits |= match entry & !NON_SECURE_EXCEPTION {
                2 => shcsr::NMIACT,
                3 => shcsr::HARDFAULTACT,
                4 => shcsr::MEMFAULTACT,
                5 => shcsr::BUSFAULTACT,
                6 => shcsr::USGFAULTACT,
                SECURE_FAULT => shcsr::SECUREFAULTACT,
                11 => shcsr::SVCALLACT,
                12 => shcsr::MONITORACT,
                14 => shcsr::PENDSVACT,
                15 => shcsr::SYSTICKACT,
                _ => 0,
            };
        }
        bits
    }

    /// Bits of a Secure register that the extension adds.
    pub(super) fn secure_read(&self, security: &ScsSecurity, offset: u32, value: u32) -> u32 {
        match offset {
            OFFSET_AIRCR => value | security.aircr,
            OFFSET_SHPR1 => value | u32::from(security.secure_fault_priority) << 24,
            OFFSET_SHCSR => {
                let shared = self.active_bits(true) & SHCSR_BUSFAULT;
                value
                    | shared
                    | security.shcsr
                    | if security.hard_fault_pending[0] {
                        shcsr::HARDFAULTPENDED
                    } else {
                        0
                    }
            }
            OFFSET_NSACR => security.nsacr,
            _ => value,
        }
    }

    /// Write the bits of a Secure register that the extension adds.
    pub(super) fn secure_write(security: &mut ScsSecurity, offset: u32, value: u32) {
        match offset {
            OFFSET_AIRCR if value & AIRCR_VECTKEY_MASK == AIRCR_VECTKEY_WRITE => {
                security.aircr = value & AIRCR_SECURE;
            }
            OFFSET_SHPR1 => security.secure_fault_priority = (value >> 24) as u8 & 0xF0,
            OFFSET_SHCSR => {
                security.shcsr = value & SHCSR_SECURE;
                security.hard_fault_pending[0] = value & shcsr::HARDFAULTPENDED != 0;
            }
            OFFSET_NSACR => security.nsacr = value & NSACR_IMPLEMENTED,
            _ => {}
        }
    }

    /// The Non-secure view of a register: what Non-secure code reads, and
    /// what Secure code reads at the `_NS` alias.
    pub(crate) fn ns_read(&self, offset: u32) -> u32 {
        let Some(security) = &self.security else {
            return 0;
        };
        let ns = &security.ns;
        let shared = security.bus_faults_are_non_secure();
        let when_shared = |mask: u32| if shared { mask } else { 0 };
        match offset {
            OFFSET_ICSR => {
                let mut entry_state = self.read(OFFSET_ICSR);
                let pending = ICSR_PENDSV_SET | ICSR_PENDST_SET;
                let hides_handler = self
                    .active
                    .last()
                    .is_some_and(|entry| entry & NON_SECURE_EXCEPTION == 0);
                if security.context.non_secure && hides_handler {
                    entry_state = entry_state & !icsr::VECTACTIVE_MASK | 1;
                }
                entry_state & !(pending | ICSR_PENDNMI_SET)
                    | ns.read(OFFSET_ICSR) & pending
                    | entry_state & when_shared(ICSR_PENDNMI_SET)
            }
            OFFSET_AIRCR => ns.read(OFFSET_AIRCR) | security.aircr & aircr::BFHFNMINS,
            OFFSET_SCR => {
                ns.scr & (scr::SEVONPEND | scr::SLEEPONEXIT)
                    | if self.scr & scr::SLEEPDEEPS == 0 {
                        self.scr & scr::SLEEPDEEP
                    } else {
                        0
                    }
            }
            OFFSET_CCR => ns.ccr & !ccr::BFHFNMIGN | self.ccr & when_shared(ccr::BFHFNMIGN),
            OFFSET_SHPR1 => ns.shpr1 & !0xFF00 | self.shpr1 & when_shared(0xFF00),
            // DEMCR.SDME is always zero: DebugMonitor is a Non-secure exception.
            OFFSET_SHPR3 => ns.shpr3 & !0xFF | self.shpr3 & 0xFF,
            OFFSET_SHCSR => {
                let shared_bits = self.shcsr & SHCSR_BUSFAULT
                    | (self.active_bits(false) | self.active_bits(true)) & SHCSR_BUSFAULT;
                ns.shcsr & !SHCSR_BUSFAULT
                    | self.active_bits(true) & !SHCSR_BUSFAULT
                    | shared_bits & when_shared(SHCSR_BUSFAULT)
                    | if security.hard_fault_pending[1] {
                        when_shared(shcsr::HARDFAULTPENDED)
                    } else {
                        0
                    }
            }
            OFFSET_CFSR => ns.cfsr & !0xFF00 | self.cfsr & when_shared(0xFF00),
            OFFSET_HFSR => self.hfsr & when_shared(u32::MAX),
            OFFSET_BFAR => self.bfar & when_shared(u32::MAX),
            OFFSET_FPCCR => {
                let faults = fpccr::HFRDY | fpccr::BFRDY;
                ns.fpccr & FPCCR_BANKED
                    | self.fpccr & !(FPCCR_BANKED | FPCCR_SECURE | faults)
                    | self.fpccr & when_shared(faults)
            }
            // SAU, SFSR, SFAR and NSACR are for Secure code only.
            0xDD0..=0xDE8 | OFFSET_NSACR => 0,
            OFFSET_VTOR
            | OFFSET_SHPR2
            | OFFSET_MMFAR
            | OFFSET_CPACR
            | OFFSET_FPCAR
            | OFFSET_FPDSCR
            | crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => ns.read(offset),
            _ => self.read(offset),
        }
    }

    /// A write to the Non-secure view of a register.
    pub(crate) fn ns_write(&mut self, offset: u32, value: u32) {
        let Some(security) = &mut self.security else {
            return;
        };
        let shared = security.bus_faults_are_non_secure();
        match offset {
            OFFSET_ICSR => {
                if shared {
                    self.write(OFFSET_ICSR, value & (ICSR_PENDNMI_SET | ICSR_PENDNMI_CLR));
                }
                if value & ICSR_PENDSV_SET != 0 {
                    self.set_pendsv_for(true, true);
                } else if value & ICSR_PENDSV_CLR != 0 {
                    self.set_pendsv_for(true, false);
                }
                if value & ICSR_PENDST_SET != 0 {
                    self.set_pendst_for(true, true);
                } else if value & ICSR_PENDST_CLR != 0 {
                    self.set_pendst_for(true, false);
                }
            }
            OFFSET_AIRCR => {
                security.ns.write(offset, value & !AIRCR_SYSRESETREQ);
                self.sysresetreq |= value & AIRCR_VECTKEY_MASK == AIRCR_VECTKEY_WRITE
                    && value & AIRCR_SYSRESETREQ != 0
                    && security.aircr & aircr::SYSRESETREQS == 0;
            }
            OFFSET_SCR => {
                security.ns.write(offset, value);
                if self.scr & scr::SLEEPDEEPS == 0 {
                    self.scr = self.scr & !scr::SLEEPDEEP | value & scr::SLEEPDEEP;
                }
            }
            OFFSET_CCR => {
                security.ns.write(offset, value);
                if shared {
                    self.ccr = self.ccr & !ccr::BFHFNMIGN | value & ccr::BFHFNMIGN;
                }
            }
            OFFSET_SHPR1 => {
                security.ns.write(offset, value);
                if shared {
                    self.shpr1 = self.shpr1 & !0xFF00 | value & 0xF000;
                }
            }
            OFFSET_SHPR3 => {
                security.ns.write(offset, value);
                self.shpr3 = self.shpr3 & !0xFF | value & 0xF0;
            }
            OFFSET_SHCSR => {
                self.unchecked = Unchecked(true);
                security.ns.write(offset, value & !SHCSR_BUSFAULT);
                if shared {
                    let mask = SHCSR_BUSFAULT & SHCSR_WRITABLE;
                    self.shcsr = self.shcsr & !mask | value & mask;
                    security.hard_fault_pending[1] = value & shcsr::HARDFAULTPENDED != 0;
                }
            }
            OFFSET_CFSR => {
                security.ns.write(offset, value & !0xFF00);
                if shared {
                    self.write(offset, value & 0xFF00);
                }
            }
            OFFSET_HFSR | OFFSET_BFAR if shared => {
                self.write(offset, value);
            }
            OFFSET_FPCCR => {
                security.ns.write(offset, value & FPCCR_BANKED);
                let mut mask = 0;
                if self.fpccr & fpccr::LSPENS == 0 {
                    mask |= fpccr::LSPEN;
                }
                if self.fpccr & fpccr::CLRONRETS == 0 {
                    mask |= fpccr::CLRONRET;
                }
                mask |= fpccr::MONRDY;
                if shared {
                    mask |= fpccr::HFRDY | fpccr::BFRDY;
                }
                self.fpccr = self.fpccr & !mask | value & mask;
            }
            OFFSET_VTOR | OFFSET_SHPR2 | OFFSET_MMFAR | OFFSET_CPACR | OFFSET_FPCAR
            | OFFSET_FPDSCR => {
                security.ns.write(offset, value);
            }
            _ => {}
        }
    }
}

//! ARMv7-M system control registers (DDI 0403E B3.2, PM0056, PM0214, PM0253).
//! Most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
use crate::v6m::systick::{self, SysTick};
use crate::v7m::exception::LazyFpContext;
use crate::v7m::pmsav7::{Access, Pmsa};
use crate::v7m::state::{CpuState, ExecMode};
use crate::v7m::{CortexM3, CortexM4F, V7mProfile};
use crate::v7m::{
    V7mChip,
    nvic::{Nvic, NvicGeometry},
};
use mimop::bus::BusError;
use serde::{Deserialize, Serialize};

const BASE: u32 = 0xe000_e000;

/// Unsupported transfer widths in the MPU register bank are bus faults,
/// not missing silicon. Other PPB holes retain the diagnostic halt.
pub fn unmodelled_m4_ppb(address: u32) -> bool {
    (0xe000_0000..0xe004_0000).contains(&address) && !(0xe000_ed90..0xe000_edbc).contains(&address)
}

/// Static interface to the core's fixed-size PMSAv7 register bank.
pub trait MpuBank {
    const CAPACITY: usize;
    fn enabled(&self) -> bool;
    fn read(&self, offset: u32) -> u32;
    fn write(&mut self, offset: u32, value: u32) -> Result<Vec<(String, String)>, &'static str>;
    fn alignment_pending(&self) -> bool;
    fn take_pending_alignment(&mut self) -> Option<(String, String)>;
    fn permits(
        &self,
        address: u32,
        size: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> bool;
    fn validate(&self) -> Result<(), &'static str>;
}

impl<const N: usize> MpuBank for Pmsa<N> {
    const CAPACITY: usize = N;
    fn enabled(&self) -> bool {
        self.enabled()
    }
    fn read(&self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write(&mut self, offset: u32, value: u32) -> Result<Vec<(String, String)>, &'static str> {
        self.write(offset, value)
    }
    #[inline]
    fn alignment_pending(&self) -> bool {
        self.alignment_pending()
    }
    fn take_pending_alignment(&mut self) -> Option<(String, String)> {
        self.take_pending_alignment()
    }
    fn permits(
        &self,
        address: u32,
        size: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> bool {
        self.permits(address, size, access, privileged, negative_priority)
    }
    fn validate(&self) -> Result<(), &'static str> {
        self.validate()
    }
}

/// Registers and CCR constraints specific to a core revision.
/// Implementations require one physical MMFAR/BFAR register, as on all Cortex-M3
/// and Cortex-M4 revisions (DDI 0403E B3.2.17-18, PM0056 / M3 DGUG 4.3.13-14,
/// PM0214 4.4.15 / M4 DGUG 4.3.11). Separate registers require another storage
/// field and a state-format version bump. For M7 we assume shared storage
/// under DDI 0403E B3.2.17–18 pending confirmation against PM0253 §4.4
/// (MMFAR and BFAR).
pub trait CoreScs:
    Default + Clone + std::fmt::Debug + Serialize + for<'de> Deserialize<'de>
{
    type Profile: V7mProfile;
    const PRIVILEGED_PPB_END: u32 = 0xe004_0000;
    type Mpu: MpuBank;
    // Core-local storage keeps the no-MPU profiles' postcard layout intact.
    fn mpu(&self) -> &Self::Mpu {
        unreachable!("no PMSAv7 storage")
    }
    fn mpu_mut(&mut self) -> &mut Self::Mpu {
        unreachable!("no PMSAv7 storage")
    }
    const CCR_RESET: u32;
    // PM0056 §4.4.4 and STM32F103.svd include TBLBASE in bits 29:9.
    const VTOR_MASK: u32 = 0x3fff_fe00;
    /// Revision-specific CCR bits outside the common ARMv7-M mask.
    fn extra_ccr_bits(_value: u32) -> u32 {
        0
    }
    /// Reject changes to fixed hardware configuration before updating storage.
    fn unsupported_write(_offset: u32, _value: u32) -> Option<&'static str> {
        None
    }
    /// Software lock of the DWT, or `None` on a core without one.
    fn dwt_locked(&self) -> Option<bool> {
        None
    }
    fn lock_dwt(&mut self, _locked: bool) {}
    const REQUIRES_STKALIGN: bool;
    const SUPPORTS_BFHFNMIGN: bool = false;
    /// Whether the core can enter lazy FP state preservation (and therefore
    /// `CpuAccessMode::LazyFp`).
    const LAZY_FP: bool;
    /// Architectural reads that bypass application privilege and batch bookkeeping.
    fn direct_sysreg(address: u32) -> bool;

    /// FP state sampled before stacking and committed only on success.
    type Capture;
    /// Whether to reserve a lazy frame and what to record if one is reserved.
    fn prepare_entry<C: V7mChip<Core = Self>>(
        cpu: &CpuState<C::Profile>,
        scs: &Scs<C>,
        exec: i16,
    ) -> (bool, Self::Capture);
    fn finish_entry<C: V7mChip<Core = Self>>(
        scs: &mut Scs<C>,
        capture: Self::Capture,
        fpcar: Option<u32>,
    );

    /// Detached because the CPU bus borrows the SCS during unstacking.
    type Pop: LazyFpContext + Copy;
    fn begin_pop<C: V7mChip<Core = Self>>(scs: &Scs<C>) -> Self::Pop;
    /// Commit the updated context or restore the original on INVPC.
    fn finish_pop<C: V7mChip<Core = Self>>(scs: &mut Scs<C>, context: Self::Pop);
    fn read(&self, offset: u32) -> Option<u32>;
    /// Return false for offsets without writable storage.
    fn write(&mut self, offset: u32, value: u32) -> bool;
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct LazyFlag(bool);
impl LazyFpContext for LazyFlag {
    fn lspact(&self) -> bool {
        self.0
    }
    fn set_lspact(&mut self, value: bool) {
        self.0 = value;
    }
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct NoFp;
impl LazyFpContext for NoFp {
    fn lspact(&self) -> bool {
        false
    }
    fn set_lspact(&mut self, _: bool) {}
}

/// Cortex-M3 r1p1 (PM0056).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CortexM3r1p1Scs {
    // ACTLR.DISMCYCINT, DISDEFWBUF and DISFOLD are stored only. Instruction
    // timing has no pipeline, folding or deferred stores (PM0056 §4).
    actlr: u32,
}

impl CoreScs for CortexM3r1p1Scs {
    type Profile = CortexM3;
    type Mpu = Pmsa<0>;
    // Cortex-M3 r2p0 and later reset CCR.STKALIGN to 1.
    const CCR_RESET: u32 = 0;
    const REQUIRES_STKALIGN: bool = false;
    const LAZY_FP: bool = false;
    fn direct_sysreg(address: u32) -> bool {
        address == 0xe000_ed14
    }

    type Capture = ();
    fn prepare_entry<C: V7mChip<Core = Self>>(
        _: &CpuState<C::Profile>,
        _: &Scs<C>,
        _: i16,
    ) -> (bool, ()) {
        (false, ())
    }
    fn finish_entry<C: V7mChip<Core = Self>>(_: &mut Scs<C>, _: (), _: Option<u32>) {}
    type Pop = NoFp;
    fn begin_pop<C: V7mChip<Core = Self>>(_: &Scs<C>) -> NoFp {
        NoFp
    }
    fn finish_pop<C: V7mChip<Core = Self>>(_: &mut Scs<C>, _: NoFp) {}

    fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0x008 => self.actlr,
            0xd00 => 0x411f_c231,
            // Treat unimplemented SCB floating-point registers as RAZ/WI.
            0xd88 | 0xf34 | 0xf38 | 0xf3c | 0xf40 | 0xf44 | 0xf48 => 0,
            _ => return None,
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            0x008 => self.actlr = value & 7,
            _ => return false,
        }
        true
    }
}

/// Cortex-M4 r0p1 (PM0214).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CortexM4r0p1Scs {
    mpu: Pmsa<8>,
    fp: FpRegisters,
}

#[doc(hidden)]
pub trait FpCore: CoreScs {
    fn fp(&self) -> &FpRegisters;
    fn fp_mut(&mut self) -> &mut FpRegisters;
}

#[doc(hidden)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FpRegisters {
    cpacr: u32,
    fpccr: u32,
    fpcar: u32,
    fpdscr: u32,
}

impl Default for FpRegisters {
    fn default() -> Self {
        Self {
            cpacr: 0,
            fpccr: 0xc000_0000,
            fpcar: 0,
            fpdscr: 0,
        }
    }
}

impl FpRegisters {
    fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0xd88 => self.cpacr,
            0xf34 => self.fpccr,
            0xf38 => self.fpcar,
            0xf3c => self.fpdscr,
            _ => return None,
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> bool {
        match offset {
            0xd88 => self.cpacr = value & 0x00f0_0000,
            0xf34 => self.fpccr = value & 0xc000_017b,
            0xf38 => self.fpcar = value & !7,
            0xf3c => self.fpdscr = value & 0x07c0_0000,
            _ => return false,
        }
        true
    }
}

macro_rules! fp_context {
    () => {
        const REQUIRES_STKALIGN: bool = true;
        const LAZY_FP: bool = true;
        fn direct_sysreg(address: u32) -> bool {
            matches!(
                address,
                0xe000_ed14 | 0xe000_ed88 | 0xe000_ef34 | 0xe000_ef38 | 0xe000_ef3c
            )
        }

        type Capture = Option<u32>;
        fn prepare_entry<C: V7mChip<Core = Self>>(
            cpu: &CpuState<C::Profile>,
            scs: &Scs<C>,
            exec: i16,
        ) -> (bool, Self::Capture) {
            let lazy = scs.fpccr() & (1 << 30) != 0;
            let fp_active = cpu.control() & 4 != 0;
            let mut capture = 0;
            if cpu.mode() == ExecMode::Thread {
                capture |= 1 << 3;
            }
            if cpu.mode() == ExecMode::Thread && cpu.control() & 1 != 0 {
                capture |= 1 << 1;
            }
            if exec > -1 {
                capture |= 1 << 4;
            }
            if scs.fault_enabled(5) && exec > scs.group_priority(scs.priority(5)) {
                capture |= 1 << 6;
            }
            if scs.fault_enabled(4) && exec > scs.group_priority(scs.priority(4)) {
                capture |= 1 << 5;
            }

            (lazy, (lazy && fp_active).then_some(capture))
        }
        fn finish_entry<C: V7mChip<Core = Self>>(
            scs: &mut Scs<C>,
            capture: Self::Capture,
            fpcar: Option<u32>,
        ) {
            if let (Some(bits), Some(address)) = (capture, fpcar) {
                scs.record_lazy_fp(address, bits);
            }
        }
        type Pop = LazyFlag;
        fn begin_pop<C: V7mChip<Core = Self>>(scs: &Scs<C>) -> LazyFlag {
            LazyFlag(scs.fpccr() & 1 != 0)
        }
        fn finish_pop<C: V7mChip<Core = Self>>(scs: &mut Scs<C>, context: LazyFlag) {
            scs.set_lspact_local(context.0);
        }
    };
}

impl FpCore for CortexM4r0p1Scs {
    fn fp(&self) -> &FpRegisters {
        &self.fp
    }
    fn fp_mut(&mut self) -> &mut FpRegisters {
        &mut self.fp
    }
}

impl CoreScs for CortexM4r0p1Scs {
    type Mpu = Pmsa<8>;
    fn mpu(&self) -> &Self::Mpu {
        &self.mpu
    }
    fn mpu_mut(&mut self) -> &mut Self::Mpu {
        &mut self.mpu
    }
    type Profile = CortexM4F;
    const CCR_RESET: u32 = 0x200;
    fp_context!();

    fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0xd00 => 0x410f_c241,
            0xd40 => 0x0000_0030,
            0xd44 => 0x0000_0200,
            0xd48 => 0x0010_0000,
            0xd4c => 0,
            0xd50 => 0x0010_0030,
            0xd54 => 0,
            0xd58 => 0x0100_0000,
            0xd5c => 0,
            0xd60 => 0x0110_1110,
            0xd64 => 0x0211_2000,
            0xd68 => 0x2123_2231,
            0xd6c => 0x0111_1131,
            0xd70 => 0x0131_0132,
            0xf40 => 0x1011_0021,
            0xf44 => 0x1100_0011,
            0x008 => 0, // ACTLR
            _ => return self.fp.read(offset),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> bool {
        self.fp.write(offset, value)
    }
}

mod dwt;
pub use dwt::Dwt;
mod m7;
pub use m7::CortexM7r1p1Scs;

/// Pending MPU op-limit violations ride in the unsupported-halt slot so the
/// exit path keeps its single `Option<&str>` test; only a pending entry pays
/// for the comparison.
pub(crate) const OP_LIMITS_PENDING: &str = "op-limits pending";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
/// Implemented Mainline system control registers.
pub struct Scs<C: V7mChip> {
    vtor: u32,
    prigroup: u32,
    scr: u32,
    ccr: u32,
    shpr: [u32; 3],
    shcsr: u32,
    cfsr: u32,
    hfsr: u32,
    dfsr: u32,
    // Cortex-M3 and Cortex-M4 implement MMFAR and BFAR as one physical
    // register, so MMARVALID and BFARVALID are mutually exclusive (DDI 0403E
    // B3.2.17-18; PM0056 / Cortex-M3 DGUG 4.3.13-14; PM0214 4.4.15 /
    // Cortex-M4 DGUG 4.3.11).
    #[serde(rename = "mmfar")]
    fault_address: u32,
    // Postcard inlines the core registers here in the original snapshot order.
    core: C::Core,
    demcr: u32,
    pub dwt: Dwt,
    dwt_ctrl: u32,
    dwt_cycle_base: u32,
    dwt_cycle_tick: u64,
    #[serde(skip)]
    unsupported: Option<&'static str>,
    #[serde(skip)]
    op_limits: Vec<(String, String)>,
    pendsv: bool,
    pendst: bool,
    nmi_pending: bool,
    vectactive: u16,
    nmi_active: bool,
    hardfault_active: bool,
    /// Share external IRQ state with the exception driver.
    pub nvic: Nvic<C::Irqs>,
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
impl<C: V7mChip> Scs<C> {
    const PRIORITY_MASK: u32 = Nvic::<C::Irqs>::PRIORITY_MASK as u32;
    const LAST_EXCEPTION: u16 = 15 + C::Irqs::IRQ_COUNT as u16;

    #[doc(hidden)]
    pub fn has_unsupported_state(&self) -> bool {
        self.unsupported_reason().is_some()
    }
    #[doc(hidden)]
    pub fn has_control_request(&self) -> bool {
        self.reset_request || self.unsupported.is_some()
    }
    #[doc(hidden)]
    pub fn scr(&self) -> u32 {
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
        const {
            assert!(C::SYSTICK_REFERENCE_DIVIDER != 0);
            assert!(C::MPU_REGIONS == 0 || C::MPU_REGIONS == <C::Core as CoreScs>::Mpu::CAPACITY);
        }
        Self {
            vtor: 0,
            prigroup: 0,
            scr: 0,
            ccr: C::Core::CCR_RESET,
            shpr: [0; 3],
            shcsr: 0,
            cfsr: 0,
            hfsr: 0,
            dfsr: 0,
            fault_address: 0,
            core: C::Core::default(),
            demcr: 0,
            dwt: Default::default(),
            dwt_ctrl: 0,
            dwt_cycle_base: 0,
            dwt_cycle_tick: 0,
            unsupported: None,
            op_limits: Vec::new(),
            pendsv: false,
            pendst: false,
            nmi_pending: false,
            vectactive: 0,
            nmi_active: false,
            hardfault_active: false,
            nvic: Nvic::new(),
            reset_request: false,
            systick: SysTick::new(u64::from(C::SYSTICK_REFERENCE_DIVIDER)),
        }
    }
    /// Reset the lazy timer at the current virtual tick.
    #[doc(hidden)]
    pub fn reset_at(&mut self, now: u64) {
        *self = Self::new();
        self.systick.advance(now);
    }
    #[doc(hidden)]
    pub fn dwt_locked(&self) -> bool {
        self.core.dwt_locked() == Some(true)
    }
    /// Open the DWT lock for a debugger access, which can neither see nor change it.
    #[doc(hidden)]
    pub fn pass_dwt_lock(&mut self) -> Option<bool> {
        let locked = self.core.dwt_locked();
        self.core.lock_dwt(false);
        locked
    }
    #[doc(hidden)]
    pub fn restore_dwt_lock(&mut self, locked: bool) {
        self.core.lock_dwt(locked);
    }
    /// Stop starts after the retiring instruction's last HCLK edge.
    pub fn pause_systick(&mut self, now: u64) {
        self.systick.advance(now);
        self.systick.pause(now);
    }
    fn write_dwt_ctrl(&mut self, value: u32) -> Result<(), BusError> {
        let mask = if C::DWT_COMPARATORS { 0x10c01 } else { 1 };
        if C::DWT_COMPARATORS && value & 0x007f_ffff & !mask != 0 {
            return Err(BusError::Unmapped {
                address: 0xe0001000,
            });
        }
        self.dwt_ctrl = value & mask;
        Ok(())
    }
    pub(crate) fn trace_exceptions(&self) -> bool {
        C::DWT_COMPARATORS && self.trace_enabled() && self.dwt_ctrl & 0x10000 != 0
    }
    /// CYCCNT is lazy. Its origin must move with virtual time while HCLK is gated.
    pub fn skip_dwt_ticks(&mut self, ticks: u64) {
        self.dwt_cycle_tick = self.dwt_cycle_tick.saturating_add(ticks);
    }
    /// Resume without charging the gated interval.
    pub fn resume_systick(&mut self, now: u64) {
        self.systick.resume(now);
    }
    /// Next SysTick transition that would require exception delivery.
    #[doc(hidden)]
    pub fn systick_deadline(&self) -> u64 {
        if self.systick.tickint() {
            self.systick.next_fire()
        } else {
            systick::NEVER
        }
    }
    /// Side-effect-free timer view at a virtual tick.
    #[doc(hidden)]
    pub fn systick_at(&self, now: u64) -> SysTick {
        self.systick.view_at(now).0
    }
    /// Read a SysTick register at the CPU access tick.
    #[doc(hidden)]
    pub fn read_at(&mut self, address: u32, now: u64) -> Result<u32, BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.advance(now);
            return Ok(if offset == systick::SYST_CALIB {
                C::SYSTICK_CALIB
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
        let v = self.read(address)?;
        if C::DWT_COMPARATORS && (0xe0001020..0xe0001060).contains(&address) && address & 15 == 8 {
            self.dwt.clear(address);
        }
        Ok(v)
    }
    /// Write a SysTick register at the CPU access tick.
    #[doc(hidden)]
    pub fn write_at(&mut self, address: u32, value: u32, now: u64) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        if (0x10..=0x1c).contains(&offset) && offset & 3 == 0 {
            self.systick.write_on_tick(offset, value, now);
            return Ok(());
        }
        if matches!(address, 0xe000_1000 | 0xe000_1004) && self.dwt_locked() {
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
                0xe000_1000 => self.write_dwt_ctrl(value)?,
                0xe000_edfc => self.demcr = value & (1 << 24),
                _ => {}
            }
            return Ok(());
        }
        self.write(address, value)
    }
    /// Latch SysTick exceptions due at the virtual-time boundary.
    #[doc(hidden)]
    pub fn consume_systick(&mut self, now: u64) {
        while self.systick_deadline() <= now {
            self.systick.advance(self.systick_deadline());
            self.pendst = true;
        }
    }
    /// Supply the configured exception priority for arbitration.
    #[doc(hidden)]
    pub fn priority(&self, n: u16) -> i16 {
        match n {
            2 => -2,
            3 => -1,
            4..=6 => ((self.shpr[0] >> (8 * (n - 4))) & Self::PRIORITY_MASK) as i16,
            11 => ((self.shpr[1] >> 24) & Self::PRIORITY_MASK) as i16,
            14..=15 => ((self.shpr[2] >> (16 + 8 * (n - 14))) & Self::PRIORITY_MASK) as i16,
            16.. if n <= Self::LAST_EXCEPTION => self.nvic.priority((n - 16) as usize) as i16,
            _ => 256,
        }
    }
    /// Apply AIRCR priority grouping before preemption comparison.
    #[doc(hidden)]
    pub fn group_priority(&self, priority: i16) -> i16 {
        if priority < 0 {
            return priority;
        }
        // AIRCR.PRIGROUP excludes bits [PRIGROUP:0] (DDI 0403E B1.5.4).
        // Raw BASEPRI may also contain unimplemented bits.
        let shift = ((self.prigroup >> 8) + 1).max(8 - C::Irqs::PRIORITY_BITS);
        priority & (-1i16 << shift)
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
            16.. if n <= Self::LAST_EXCEPTION => {
                self.nvic.is_pending((n - 16) as usize) && self.nvic.is_enabled((n - 16) as usize)
            }
            _ => false,
        }
    }
    /// Report whether any exception can enter arbitration at this boundary.
    #[doc(hidden)]
    pub fn any_pending(&self) -> bool {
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
    /// Pend an asynchronous device store fault for arbitration after retirement.
    pub fn pend_busfault(&mut self) {
        self.shcsr |= 1 << 14;
    }
    /// Consume an exception request on entry.
    #[doc(hidden)]
    pub fn clear_pending(&mut self, n: u16) {
        match n {
            2 => self.nmi_pending = false,
            4 => self.shcsr &= !(1 << 13),
            5 => self.shcsr &= !(1 << 14),
            6 => self.shcsr &= !(1 << 12),
            11 => self.shcsr &= !(1 << 15),
            14 => self.pendsv = false,
            15 => self.pendst = false,
            16.. if n <= Self::LAST_EXCEPTION => self.nvic.clear_pending((n - 16) as usize),
            _ => {}
        }
    }
    /// Pend the NMI while its line is high, except while the handler runs.
    pub fn hold_nmi(&mut self, high: bool) {
        self.nmi_pending |= high && !self.nmi_active;
    }
    /// Report handler occupancy for return integrity checks.
    #[doc(hidden)]
    pub fn active(&self, n: u16) -> bool {
        match n {
            2 => self.nmi_active,
            3 => self.hardfault_active,
            4 => self.shcsr & 1 != 0,
            5 => self.shcsr & 2 != 0,
            6 => self.shcsr & 8 != 0,
            11 => self.shcsr & (1 << 7) != 0,
            14 => self.shcsr & (1 << 10) != 0,
            15 => self.shcsr & (1 << 11) != 0,
            16.. if n <= Self::LAST_EXCEPTION => self.nvic.is_active((n - 16) as usize),
            _ => false,
        }
    }
    /// Count nested handlers for exception return validation.
    #[doc(hidden)]
    pub fn active_count(&self) -> u32 {
        u32::from(self.nmi_active)
            + u32::from(self.hardfault_active)
            + (self.shcsr & 0x0000_0d8b).count_ones()
            + self.nvic.active_count()
    }
    /// Supply the vector table base for exception entry.
    #[doc(hidden)]
    pub fn vtor(&self) -> u32 {
        self.vtor
    }
    /// Allow instruction data faults to be ignored at negative priority.
    pub fn bfhfnmign(&self) -> bool {
        C::Core::SUPPORTS_BFHFNMIGN && self.ccr & (1 << 8) != 0
    }

    /// Supply exception return configuration.
    #[doc(hidden)]
    pub fn ccr(&self) -> u32 {
        self.ccr
    }
    /// Check whether a configurable fault can preempt.
    #[doc(hidden)]
    pub fn fault_enabled(&self, n: u16) -> bool {
        self.shcsr
            & (1 << match n {
                4 => 16,
                5 => 17,
                6 => 18,
                _ => return false,
            })
            != 0
    }
    #[inline]
    pub fn exception_limits_pending(&self) -> bool {
        C::MPU_REGIONS != 0 && self.core.mpu().alignment_pending()
    }
    /// Exception delivery can bypass take_control and the normal bus policy boundary.
    pub fn apply_exception_limits(
        &mut self,
        recorder: &mut mimop::op_limits::OpLimitRecorder,
        policy: mimop::board::OpLimitPolicy,
        tick: u64,
        pc: u32,
        halt: &mut Option<String>,
    ) {
        if C::MPU_REGIONS != 0
            && let Some(violation) = self.core.mpu_mut().take_pending_alignment()
        {
            recorder.apply(policy, vec![violation], tick, pc, halt);
        }
    }
    pub fn mpu_enabled(&self) -> bool {
        C::MPU_REGIONS != 0 && self.core.mpu().enabled()
    }
    pub fn mpu(&self) -> Option<&<C::Core as CoreScs>::Mpu> {
        (C::MPU_REGIONS != 0).then(|| self.core.mpu())
    }
    /// Preserve precise fault status for guest software.
    #[doc(hidden)]
    pub fn latch_fault(&mut self, cfsr: u32, fault_address: Option<u32>, forced: bool) {
        self.cfsr |= cfsr;
        if let Some(address) = fault_address {
            self.fault_address = address;
            let memory = cfsr & 2 != 0;
            self.cfsr &= !((1 << 7) | (1 << 15));
            self.cfsr |= if memory { 1 << 7 } else { 1 << 15 };
        }
        if forced {
            self.hfsr |= 1 << 30;
        }
    }
    /// Record a vector fetch fault for HardFault diagnosis.
    #[doc(hidden)]
    pub fn latch_vecttbl(&mut self) {
        self.hfsr |= 1 << 1;
    }
    fn unsupported_reason(&self) -> Option<&'static str> {
        self.unsupported.filter(|r| *r != OP_LIMITS_PENDING)
    }

    /// Either a halt reason or [`OP_LIMITS_PENDING`].
    pub(crate) fn take_control_slot(&mut self) -> Option<&'static str> {
        self.unsupported.take()
    }
    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        // Host writes drain violations without going through take_control.
        if self.unsupported == Some(OP_LIMITS_PENDING) {
            self.unsupported = None;
        }
        std::mem::take(&mut self.op_limits)
    }
    /// Consume a pending deterministic unsupported-operation halt.
    pub fn take_unsupported(&mut self) -> Option<&'static str> {
        let reason = self.unsupported_reason()?;
        self.unsupported = None;
        Some(reason)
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
            unsupported_request: self.unsupported_reason(),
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
                    C::SYSTICK_CALIB
                } else {
                    self.systick.peek(offset)
                }
            }
            // ICTR encodes the number of 32-IRQ groups minus one.
            0x004 => (C::Irqs::IMPLEMENTED.len() - 1) as u32,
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
            0xd90..=0xdb8 if C::MPU_REGIONS != 0 && offset & 3 == 0 => {
                self.core.mpu().read(offset - 0xd90)
            }
            0xd90..=0xdb8 if C::MPU_RAZ_WI && offset & 3 == 0 => 0,
            0..=0xfff => {
                return self.core.read(offset).ok_or(BusError::Unmapped { address });
            }
            // DWT sits outside the SCS window; its arms stay last so SCS accesses skip them.
            _ if address == 0xe000_1fb0 => 0,
            _ if address == 0xe000_1fb4 => match self.core.dwt_locked() {
                Some(locked) => 1 | u32::from(locked) << 1,
                None => 0,
            },
            _ if address == 0xe000_1000 => {
                self.dwt_ctrl | if C::DWT_COMPARATORS { 4 << 28 } else { 0 }
            }
            _ if C::DWT_COMPARATORS && (0xe0001020..0xe0001060).contains(&address) => self
                .dwt
                .read(address)
                .ok_or(BusError::Unmapped { address })?,
            _ if address == 0xe000_1004 => self.dwt_cycle_base,
            _ => return Err(BusError::Unmapped { address }),
        };
        Ok(v)
    }
    /// Write a word system register.
    pub fn write(&mut self, address: u32, value: u32) -> Result<(), BusError> {
        let offset = address.wrapping_sub(BASE);
        if let Some(reason) = C::Core::unsupported_write(offset, value) {
            self.unsupported = Some(reason);
            return Ok(());
        }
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
            0xd08 => self.vtor = value & C::Core::VTOR_MASK,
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
                if C::Core::REQUIRES_STKALIGN && value & 0x200 == 0 {
                    self.unsupported = Some("unsupported: CCR.STKALIGN=0");
                }
                if !C::Core::SUPPORTS_BFHFNMIGN && value & (1 << 8) != 0 {
                    self.unsupported = Some("unsupported: CCR.BFHFNMIGN=1");
                }
                self.ccr = (value & 0x31b) | C::Core::extra_ccr_bits(value);
            }
            0xd18..=0xd20 if offset & 3 == 0 => {
                self.shpr[((offset - 0xd18) / 4) as usize] = value
                    & match offset {
                        0xd18 => Self::PRIORITY_MASK * 0x0001_0101,
                        0xd1c => Self::PRIORITY_MASK << 24,
                        _ => Self::PRIORITY_MASK * 0x0101_0000,
                    }
            }
            // Active bits are architecturally read/write so an RTOS can restore
            // a saved context; keeping the stack consistent is software's job
            // (DDI 0403E B3.2.13, PM0214 4.4.9, PM0056 4.4.9).
            0xd24 => self.shcsr = value & 0x0007_fd8b,
            0xd28 => self.cfsr &= !value,
            0xd2c => self.hfsr &= !value,
            0xd30 => self.dfsr &= !value,
            0xd34 => self.fault_address = value,
            0xd38 => self.fault_address = value,
            0xd3c => {}
            0xd90..=0xdb8 if C::MPU_REGIONS != 0 && offset & 3 == 0 => {
                match self.core.mpu_mut().write(offset - 0xd90, value) {
                    Ok(violations) => {
                        if !violations.is_empty() {
                            self.op_limits.extend(violations);
                            self.unsupported.get_or_insert(OP_LIMITS_PENDING);
                        }
                    }
                    Err(reason) => self.unsupported = Some(reason),
                }
            }
            _ if self.core.write(offset, value) => {}
            _ if address == 0xe000_1fb0 => self.core.lock_dwt(value != 0xc5ac_ce55),
            _ if matches!(address, 0xe000_1000..=0xe000_1fff) && self.dwt_locked() => {}
            _ if C::DWT_COMPARATORS && (0xe0001020..0xe0001060).contains(&address) => {
                self.dwt.write(address, value)?
            }
            _ if address == 0xe000_1000 => self.write_dwt_ctrl(value)?,
            _ if address == 0xe000_1004 => self.dwt_cycle_base = value,
            _ => {
                self.read(address)?;
                return Ok(());
            }
        }
        Ok(())
    }
    fn lane_supported(address: u32, bytes: u32) -> bool {
        let base = address & !3;
        // PM0214 §4.5 and PM0253 §4.6 permit separate halfword accesses to the size and
        // attribute halves of RASR, including its three aliases.
        let rasr = C::MPU_REGIONS != 0
            && bytes == 2
            && address & 1 == 0
            && matches!(base, 0xe000_eda0 | 0xe000_eda8 | 0xe000_edb0 | 0xe000_edb8);
        rasr || (((0xe000_ed18..0xe000_ed24).contains(&base) || base == 0xe000_ed28)
            && (address & 3) + bytes <= 4)
    }

    /// Read a supported sub-register lane.
    pub fn read_lane(&self, address: u32, bytes: u32) -> Result<u32, BusError> {
        let base = address & !3;
        if !Self::lane_supported(address, bytes) {
            return Err(BusError::Unmapped { address });
        }
        Ok((self.read(base)? >> ((address & 3) * 8)) & (u32::MAX >> (32 - bytes * 8)))
    }
    /// Write a supported sub-register lane.
    pub fn write_lane(&mut self, address: u32, bytes: u32, value: u32) -> Result<(), BusError> {
        let base = address & !3;
        if !Self::lane_supported(address, bytes) {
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
impl<C: V7mChip> Default for Scs<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: V7mChip> Scs<C> {
    #[doc(hidden)]
    pub fn stkalign(&self) -> bool {
        C::Core::REQUIRES_STKALIGN || self.ccr & (1 << 9) != 0
    }
}

impl<C: V7mChip<Core: FpCore>> Scs<C> {
    /// Supply lazy FP stacking configuration to the core.
    #[doc(hidden)]
    pub fn fpccr(&self) -> u32 {
        self.core.fp().fpccr
    }
    /// Keep lazy FP state synchronized after exception return.
    #[doc(hidden)]
    pub fn set_lspact_local(&mut self, active: bool) {
        self.core.fp_mut().fpccr = (self.core.fp().fpccr & !1) | u32::from(active);
    }
    /// Preserve ARMv7-M lazy FP capture state.
    #[doc(hidden)]
    pub fn record_lazy_fp(&mut self, address: u32, bits: u32) {
        self.core.fp_mut().fpcar = address;
        self.core.fp_mut().fpccr = (self.core.fp().fpccr & !0x0000_017b) | (bits & 0x0000_017a) | 1;
    }
}

impl<C: V7mChip<Core: FpCore>> LazyFpContext for Scs<C> {
    fn lspact(&self) -> bool {
        self.core.fp().fpccr & 1 != 0
    }
    fn set_lspact(&mut self, active: bool) {
        self.set_lspact_local(active);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct TestChip<T, const REGIONS: usize = 0, const RAZ: bool = false>(
        std::marker::PhantomData<T>,
    );
    impl<T: CoreScs + 'static, const REGIONS: usize, const RAZ: bool> V7mChip
        for TestChip<T, REGIONS, RAZ>
    {
        type Profile = T::Profile;
        type Core = T;
        type Irqs = crate::v7m::nvic::FourWords;
        const SYSTICK_REFERENCE_DIVIDER: u32 = 8;
        const SYSTICK_CALIB: u32 = 0;
        const MPU_REGIONS: usize = REGIONS;
        const MPU_RAZ_WI: bool = RAZ;
    }

    type M4 = Scs<TestChip<CortexM4r0p1Scs>>;
    type M3 = Scs<TestChip<CortexM3r1p1Scs>>;

    #[test]
    fn four_bit_group_priority_matches_previous_split() {
        let mut scs = M4::new();
        for prigroup in 0u32..=7 {
            scs.write(BASE + 0xd0c, 0x05fa_0000 | (prigroup << 8))
                .unwrap();
            let sub_bits = prigroup.saturating_sub(3).min(4);
            for priority in 0..=0xff {
                let expected = priority & !((1 << (sub_bits + 4)) - 1);
                assert_eq!(
                    scs.group_priority(priority),
                    expected,
                    "PRIGROUP={prigroup}, priority={priority:#x}"
                );
            }
        }
    }

    #[test]
    fn fourth_word_extends_exception_range() {
        let mut scs = M4::new();
        assert_eq!(scs.read(BASE + 4), Ok(3));
        scs.nvic.write(0xe000_e10c, 1).unwrap();
        scs.nvic.set_pending(96);
        assert!(scs.pending(112));
        assert_eq!(scs.priority(112), 0);
        assert_eq!(scs.priority(113), 256);
        scs.clear_pending(112);
        assert!(!scs.pending(112));
        scs.nvic.set_active(96, true);
        assert!(scs.active(112));
        assert!(!scs.active(113));
    }

    #[test]
    fn sevonpend_observes_the_fourth_word_once_per_pending_edge() {
        let mut scs = M4::new();
        let mut sleep = crate::v7m::sleep::SleepState::default();
        scs.write(BASE + 0xd10, 1 << 4).unwrap();
        scs.nvic.set_pending(96);
        sleep.observe_pending(&scs);
        assert!(sleep.event);
        sleep.event = false;
        sleep.observe_pending(&scs);
        assert!(!sleep.event);
        scs.clear_pending(112);
        sleep.observe_pending(&scs);
        scs.nvic.set_pending(96);
        sleep.observe_pending(&scs);
        assert!(sleep.event);
    }

    #[test]
    fn lazy_fp_context_updates_only_lspact() {
        let mut scs = M4::new();
        assert!(!scs.lspact());
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0000));
        scs.set_lspact(true);
        assert!(scs.lspact());
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0001));
        scs.set_lspact(false);
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0000));
    }
    #[test]
    fn fault_status_is_write_one_to_clear_and_fp_status_is_writable() {
        let mut scs = M4::new();
        scs.cfsr = 0x1234;
        scs.hfsr = 0x4000_0002;
        scs.dfsr = 0x1f;
        scs.write(0xe000_ed28, 0x0030).unwrap();
        scs.write(0xe000_ed2c, 0x2).unwrap();
        scs.write(0xe000_ed30, 0x05).unwrap();
        assert_eq!(scs.read(0xe000_ed28), Ok(0x1204));
        assert_eq!(scs.read(0xe000_ed2c), Ok(0x4000_0000));
        assert_eq!(scs.read(0xe000_ed30), Ok(0x1a));
        scs.write(0xe000_ef34, u32::MAX).unwrap();
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_017b));
        assert_eq!(scs.read(0xe000_ef34).unwrap() & (1 << 10), 0);
        scs.write(0xe000_ef34, 0).unwrap();
        assert_eq!(scs.read(0xe000_ef34), Ok(0));
    }

    #[test]
    fn lazy_fp_capture_ignores_reserved_bit_ten() {
        let mut scs = M4::new();
        scs.record_lazy_fp(0x2000_0100, 1 << 10 | 1 << 8 | 1 << 4);
        assert_eq!(scs.read(0xe000_ef34), Ok(0xc000_0111));
    }

    #[test]
    fn cyccnt_runs_at_virtual_hclk_only_when_trace_and_counter_enabled() {
        check(M3::new());
        check(M4::new());
        fn check<C: V7mChip>(mut scs: Scs<C>) {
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
    #[test]
    fn pending_gate_requires_enabled_irq_or_deliverable_system_exception() {
        check(M3::new());
        check(M4::new());
        fn check<C: V7mChip>(mut scs: Scs<C>) {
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
    }
    #[test]
    fn mmfar_and_bfar_are_one_physical_register() {
        const MMFAR: u32 = 0xe000_ed34;
        const BFAR: u32 = 0xe000_ed38;
        const MMARVALID: u32 = 1 << 7;
        const BFARVALID: u32 = 1 << 15;
        check(M3::new());
        check(M4::new());
        fn check<C: V7mChip>(mut scs: Scs<C>) {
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
    }
    #[test]
    fn shcsr_active_bits_support_context_restore_writes() {
        check(M3::new());
        check(M4::new());
        fn check<C: V7mChip>(mut scs: Scs<C>) {
            scs.write(0xe000_ed24, 0x0000_0d8b).unwrap();
            assert_eq!(scs.read(0xe000_ed24), Ok(0x0000_0d8b));
            scs.write(0xe000_ed24, 0).unwrap();
            assert_eq!(scs.read(0xe000_ed24), Ok(0));
        }
    }
    #[test]
    fn cfsr_lanes_are_independent_w1c() {
        check(M3::new());
        check(M4::new());
        fn check<C: V7mChip>(mut scs: Scs<C>) {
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
}

#[cfg(test)]
mod m7_tests;

use crate::{Chip, bus::Bus};
use mimop::time::Tick;
use mimop_cortex_m::v7m::{
    CortexM4F,
    decode_cache::{DecodeCache, InsnFlags},
    exc_return::is_exc_return,
    execute::FusedState,
    fetch_policy::{DirectFetch, FetchPolicy},
    fused::execute_one_cached_classified,
    state::{CpuState, ExecMode},
};
use mimop_cortex_m::v7m::{
    bus::{PollBus, V7mBus},
    cpu_bus::{AccessContext, CpuView},
    delivery as exception,
    scs::Scs,
    sleep::SleepState,
    system::{self, Exit},
};

// Reuse the protection decision only within a batch. MPU and ACL writes end it.
struct FlashFetch(bool);
impl FetchPolicy<(), CpuView<'_, Bus, true, AccessContext>> for FlashFetch {
    #[inline(always)]
    fn word(
        &mut self,
        view: &CpuView<'_, Bus, true, AccessContext>,
        _: &(),
        pc: u32,
    ) -> Option<u32> {
        if self.0
            && let Some(bytes) = view.bus.flash.get(pc as usize..)?.first_chunk::<4>()
        {
            return Some(u32::from_le_bytes(*bytes));
        }
        None
    }
    #[inline(always)]
    fn halfword(
        &mut self,
        view: &CpuView<'_, Bus, true, AccessContext>,
        ctx: &(),
        pc: u32,
    ) -> Option<u16> {
        DirectFetch.halfword(view, ctx, pc)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct System {
    #[serde(skip)]
    debug: mimop::debug::DebugState,
    #[serde(skip)]
    boundary_dirty: bool,
    pub bus: Bus,
    pub cpu: CpuState<CortexM4F>,
    scs: Scs<Chip>,
    sleep: SleepState<Chip>,
    #[serde(skip, default = "DecodeCache::new")]
    cache: DecodeCache<CortexM4F>,
    pub tick: Tick,
    pub executed: u64,
    pub halt: Option<String>,
}
impl Default for System {
    fn default() -> Self {
        Self {
            debug: Default::default(),
            boundary_dirty: false,
            bus: Bus::default(),
            cpu: fresh_cpu(),
            scs: Scs::new(),
            sleep: Default::default(),
            cache: DecodeCache::new(),
            tick: Tick(0),
            executed: 0,
            halt: None,
        }
    }
}
impl System {
    pub fn boot(&mut self) {
        self.cpu = fresh_cpu();
        self.cpu
            .set_sp_main(self.bus.peek(self.bus.boot_vectors, 4).unwrap() & !3);
        self.cpu
            .set_pc(self.bus.peek(self.bus.boot_vectors + 4, 4).unwrap() & !1);
        self.scs.reset_at(self.tick.0);
        self.sleep = Default::default();
        self.cache = DecodeCache::new();
    }
    pub fn sync(&mut self) {
        self.sync_mode(false)
    }
    fn sync_mode(&mut self, debug: bool) {
        if self.bus.erase_due.is_some_and(|due| due <= self.tick.0) {
            self.bus.erase_due = None;
            self.bus.recover();
            self.boot();
        }
        if self.bus.power_transition(debug, self.tick.0) {
            self.boot();
        }
        self.bus.set_now(self.tick);
        self.bus.update_trace_sync(&mut self.scs);
        if !self.bus.running() && (self.bus.powered_down() || self.bus.reset_held()) {
            return;
        }
        if let Some(reason) = self.bus.failure.take() {
            self.halt = Some(reason)
        }
        if self.scs.systick_deadline() <= self.tick.0 {
            self.scs.consume_systick(self.tick.0)
        }
        match self.bus.sample(&mut self.scs.nvic) {
            crate::bus::Action::None => {}
            crate::bus::Action::Flush => self.cache = DecodeCache::new(),
            crate::bus::Action::Reset => {
                self.bus.dog_reset();
                self.boot()
            }
        }
        if self.bus.watch_nmi() {
            self.scs.write(0xe000ed04, 1 << 31).unwrap();
        }
        self.sleep.observe_pending(&self.scs);
    }
    pub fn idle_deadline(&self) -> Option<u64> {
        if self.bus.powered_down() || self.bus.reset_held() {
            return Some(
                self.bus
                    .erase_due
                    .or(self.bus.analog_wake)
                    .unwrap_or(u64::MAX),
            );
        }
        if self.sleep.clone().wake(&self.cpu, &self.scs) {
            return None;
        }
        Some(
            self.bus
                .next_event()
                .map_or(u64::MAX, |t| t.0)
                .min(self.scs.systick_deadline()),
        )
    }
    pub fn run(&mut self, end: Tick, mut observe: impl FnMut(&Self)) {
        if self.debug.halted() {
            self.bus.watchdog_halt(true);
            while self.tick < end && self.halt.is_none() {
                self.tick = self
                    .bus
                    .next_event()
                    .unwrap_or(end)
                    .min(end)
                    .min(Tick(self.bus.erase_due.unwrap_or(u64::MAX)));
                self.sync_mode(true);
                observe(self);
            }
            self.bus.watchdog_halt(false);
            return;
        }
        while self.tick < end && self.halt.is_none() {
            if let Err(reason) = self.batch::<false>(end) {
                self.halt = Some(reason)
            }
            self.sync();
            observe(self);
        }
    }
    /// Pass the time in reset or System OFF. False if a debugger keeps the CPU running.
    #[cold]
    fn stay_off<const DEBUG: bool>(&mut self, end: Tick) -> bool {
        if self.bus.reset_held() {
            self.tick = end.min(Tick(self.bus.erase_due.unwrap_or(u64::MAX)));
            return true;
        }
        if !self.bus.powered_down() {
            return false;
        }
        if DEBUG {
            self.sync_mode(true);
            return false;
        }
        self.tick = end.min(Tick(self.bus.analog_wake.unwrap_or(u64::MAX)));
        true
    }
    fn batch<const DEBUG: bool>(&mut self, end: Tick) -> Result<(), String> {
        if !self.bus.running() && self.stay_off::<DEBUG>(end) {
            return Ok(());
        }
        let was_sleeping = self.sleep.kind.is_some();
        let awake = self.sleep.wake(&self.cpu, &self.scs);
        if awake && was_sleeping {
            self.bus.cpu_sleep(false);
        }
        let until = self
            .bus
            .next_event()
            .unwrap_or(end)
            .min(end)
            .min(Tick(self.bus.analog_wake.unwrap_or(u64::MAX)))
            .min(Tick(self.scs.systick_deadline()));
        if !awake || (self.bus.flash_busy() && self.cpu.pc() < Bus::FLASH_SIZE) {
            self.tick = until;
            return Ok(());
        }
        if let Some(n) = exception::choose(&self.cpu, &self.scs) {
            exception::take(&mut self.cpu, &mut self.bus, &mut self.scs, n)?;
            self.sleep.event = true;
        }
        if let Some(due) = self.bus.xip_wait(self.cpu.pc(), self.tick.0) {
            self.tick = until
                .min(Tick(due))
                .min(self.bus.next_event().unwrap_or(end));
            return Ok(());
        }
        let exits = if self.cpu.mode() == ExecMode::Handler || self.bus.flash_busy() {
            InsnFlags::EXIT | InsnFlags::MAY_WRITE_PC
        } else {
            InsnFlags::EXIT
        };
        let watching = self.scs.dwt.active();
        if watching {
            self.scs.dwt_begin(self.cpu.pc(), self.tick.0 + 1);
        }
        let check_fetch = self.bus.acl_enabled || self.scs.mpu_enabled();
        let until = if self.bus.track_fetch(self.cpu.pc())
            || self.bus.watching()
            || check_fetch
            || watching
            || (0x12000000..0x1a000000).contains(&self.cpu.pc())
        {
            until.min(Tick(self.tick.0 + 1))
        } else {
            until
        };
        let context = AccessContext::current::<true, _>(&self.cpu, &self.scs);
        let mut view = CpuView::<_, true, _>::new(&mut self.bus, &mut self.scs, context);
        if check_fetch {
            let pc = self.cpu.pc();
            if !view.fetch_permitted(pc) || view.bus.denied(pc, 2, 2) {
                let (n, flags) = if !view.fetch_permitted(pc) {
                    (4, 1)
                } else {
                    (5, 1 << 8)
                };
                self.tick.0 += 1;
                return exception::fault(&mut self.cpu, view.bus, view.scs, n, flags, None);
            }
        }
        let start = self.tick.0;
        let mut fused = FusedState::new();
        let pc = loop {
            let pc = self.cpu.pc();
            view.tick = self.tick;
            let outcome = execute_one_cached_classified::<true, _, _, _>(
                &mut self.cpu,
                &mut view,
                &(),
                &mut (),
                &mut self.cache,
                &mut FlashFetch(!check_fetch),
                &mut fused,
            );
            self.tick.0 += 1;
            if DEBUG && watching && view.scs.dwt.hit().is_some() {
                self.debug.trap();
            }
            if outcome.is_fault() || outcome.flags().has(exits) || view.touched_scs {
                self.executed += self.tick.0 - start;
                let result = fused.finish(outcome);
                if DEBUG
                    && matches!(
                        result,
                        Err(mimop_cortex_m::v7m::execute::CpuError::Breakpoint { .. })
                    )
                    && self.debug.trap()
                {
                    self.executed -= 1;
                    self.tick.0 -= 1;
                    return Ok(());
                }
                if let Err(error) = &result {
                    use mimop::bus::BusError;
                    use mimop_cortex_m::v7m::execute::CpuError;
                    // An unmapped address halts below, since it can be a register that
                    // mimop lacks. The execute-never regions hold no code on any chip.
                    let fault = match *error {
                        CpuError::BusError(BusError::ReadOnly { address }) => {
                            Some((5, 1 << 9, Some(address)))
                        }
                        CpuError::BusError(BusError::Unmapped { address })
                            if !view.bus.denied(address, 4, 2) =>
                        {
                            None
                        }
                        CpuError::FetchError(BusError::Unmapped { address })
                            if !exception::default_map_xn(address) =>
                        {
                            None
                        }
                        _ => exception::classify(error),
                    };
                    if let Some((n, bits, address)) = fault {
                        self.sleep.event = true;
                        return exception::fault(
                            &mut self.cpu,
                            view.bus,
                            view.scs,
                            n,
                            bits,
                            address,
                        );
                    }
                }
                result.map_err(|e| {
                    use mimop::bus::BusError;
                    use mimop_cortex_m::v7m::execute::CpuError;
                    if let CpuError::BusError(BusError::Unmapped { address }) = e {
                        format!(
                            "unsupported {} at {address:#010x} PC {pc:#010x}",
                            crate::bus::name(address)
                        )
                    } else {
                        system::cpu_halt(&e, pc)
                    }
                })?;
                break pc;
            }
            if view.needs_boundary || self.tick >= until {
                self.executed += self.tick.0 - start;
                return Ok(());
            }
        };
        if self.cpu.mode() == ExecMode::Handler && is_exc_return(self.cpu.pc()) {
            exception::return_from(&mut self.cpu, &mut self.bus, &mut self.scs, pc)?;
            self.sleep.event = true;
            if let Some(reason) =
                system::sleep_on_exit(self.cpu.mode(), &self.scs, &mut self.sleep, pc)
            {
                return Err(reason);
            }
        }
        match system::take_control(
            &mut self.cpu,
            &mut self.scs,
            &mut self.sleep,
            pc,
            &mut Default::default(),
        ) {
            Some(Exit::Reset) => {
                self.bus.soft_reset();
                self.boot()
            }
            Some(Exit::Halt(reason)) => return Err(reason),
            None => {}
        }
        if self.sleep.kind.is_some() {
            self.bus.set_now(self.tick);
            self.bus.cpu_sleep(true);
        }
        Ok(())
    }
}
fn fresh_cpu() -> CpuState<CortexM4F> {
    CpuState {
        reg: Default::default(),
        wfe_requested: false,
        wfi_requested: false,
        sev_requested: false,
        coproc: (),
        local_monitor: None,
        observe: Default::default(),
    }
}

impl System {
    pub fn validate(&self) -> Result<(), mimop::state::StateError> {
        use mimop::state::StateError;
        system::validate_monitor(&self.cpu)?;
        system::validate_nvic(&self.scs)?;
        self.scs
            .mpu()
            .ok_or_else(|| StateError::InvalidState("missing MPU".into()))?
            .validate()
            .map_err(|s| StateError::InvalidState(s.into()))?;
        if self.executed > self.tick.0
            || !self.bus.valid(self.tick.0)
            || self.tick.0 == u64::MAX
            || (!self.bus.powered_down() && self.scs.systick_deadline() <= self.tick.0)
        {
            return Err(StateError::InvalidState(
                "nRF52840 memory, clock or peripheral state".into(),
            ));
        }
        Ok(())
    }
}

impl mimop::usb::link::Controller for System {
    type Device = crate::usbd::Device;

    fn link(&self) -> &mimop::usb::link::Link<Self::Device> {
        self.bus.link()
    }
    fn link_mut(&mut self) -> &mut mimop::usb::link::Link<Self::Device> {
        self.bus.link_mut()
    }
    fn change_cable(&mut self, plugged: bool) {
        self.bus.change_cable(plugged);
        // A POWER interrupt can wake the core even when unplugging cancels its last deadline.
        self.sync();
    }
    fn schedule_usb(&mut self) {
        self.bus.schedule_usb()
    }
}

#[cfg(test)]
#[test]
fn unplug_pends_power_without_another_instruction() {
    use mimop::bus::BusAccessor;
    use mimop::usb::UsbHost;
    let mut s = System::default();
    s.bus.usb.wired = true;
    s.set_cable(true);
    s.bus.write32(&(), 0x40000304, 1 << 8).unwrap();
    s.set_cable(false);
    assert!(s.scs.nvic.is_pending(0));
}

// Arm DDI0403E C1.5, halting debug and BKPT. nRF52840 PS v4.0, Memory.
#[test]
fn debug_contract() {
    use mimop::debug::{DebugTarget, StopReason};
    let mut s = System::default();
    assert_eq!(s.write_memory(0, &[1, 32, 254, 231]), 4);
    let mut plain = System::default();
    plain.write_memory(0, &[1, 32, 254, 231]);
    plain.run(Tick(80), |_| {});
    s.run_until_stop(Tick(80));
    assert_eq!(
        (plain.tick, plain.executed, plain.cpu.pc()),
        (s.tick, s.executed, s.cpu.pc())
    );
    assert_eq!(s.write_memory(2, &[0, 190]), 2);
    assert_eq!(s.single_step(0), StopReason::Breakpoint(2));
    assert_eq!(s.tick, Tick(80));
}

mod debug {
    use super::*;
    use mimop::bus::{BusAccessor, BusError};
    use mimop_cortex_m::v7m::{cpu_bus::CpuBus, elf::ElfTarget};
    mimop_cortex_m::impl_cortex_m_debug!([] System,v7m,mimop::debug::arm_reg::S31+1);
    impl mimop_cortex_m::debug::CortexMDebug for System {
        type Profile = mimop_cortex_m::debug::ArmV7EMFpu;
        fn dwt(&mut self) -> Option<&mut mimop_cortex_m::v7m::scs::Dwt> {
            Some(&mut self.scs.dwt)
        }
        fn dwt_hit(&self) -> Option<(u32, u32)> {
            self.scs.dwt.hit()
        }
    }
    impl System {
        fn reset(&mut self) -> Result<(), String> {
            self.halt = None;
            self.bus.soft_reset();
            self.boot();
            Ok(())
        }
        fn halt_reason(&self) -> Option<&str> {
            self.halt.as_deref()
        }
        fn is_halted(&self) -> bool {
            self.halt.is_some()
        }
        fn debug_pc(&self) -> u32 {
            self.cpu.pc()
        }
        fn wake_for_debug(&mut self) {
            if self.bus.powered_down() {
                self.sync_mode(true)
            }
            if self.sleep.wake_for_debug() {
                self.bus.cpu_sleep(false)
            }
        }
        fn peek(&self, a: u32, w: usize) -> Option<u32> {
            self.bus.peek(a, w)
        }
        pub(super) fn debug_read_word(&mut self, a: u32) -> Option<u32> {
            if (0xe000e010..=0xe000e018).contains(&a) {
                return Some(self.scs.systick_at(self.tick.0).peek(a - 0xe000e000));
            }
            self.bus.debug_access = true;
            let mut b = CpuBus::new(&mut self.bus, &mut self.scs, true);
            b.tick = self.tick;
            let result = b.read32(&(), a).ok();
            self.bus.debug_access = false;
            result
        }
        pub(super) fn cpu_write_sized(&mut self, a: u32, d: &[u8]) -> Result<(), BusError> {
            self.bus.debug_access = true;
            let mut b = CpuBus::new(&mut self.bus, &mut self.scs, true);
            b.tick = self.tick;
            let result = Self::write_bus(&mut b, a, d);
            self.bus.debug_access = false;
            result
        }
        fn debug_patch(&mut self, a: u32, b: u8) -> bool {
            if self.bus.denied(a, 1, 1) {
                return true;
            }
            if self.peek(a, 1).is_none() {
                return false;
            }
            if a < crate::bus::RAM {
                self.bus.load_flash(a as usize, &[b])
            } else {
                self.bus.load_sram((a - crate::bus::RAM) as usize, &[b])
            }
            true
        }
        fn invalidate_debug_code(&mut self) {
            self.cache = DecodeCache::new()
        }
        fn run_until_mode<const DEBUG: bool>(&mut self, end: Tick) {
            while self.tick < end && self.halt.is_none() && !self.debug.trapped() {
                if let Err(e) = self.batch::<DEBUG>(end) {
                    self.halt = Some(e)
                }
                self.sync_mode(DEBUG)
            }
        }
        fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
            self.sync_mode(true);
            |s| {
                s.run_until_mode::<true>(Tick(s.tick.0 + 1));
                s.halt.is_none()
            }
        }
    }
}

// nRF52840 PS v4.0, CTRL-AP, FICR and NVMC. ADIv5 IHI0031 MEM-AP.
#[test]
fn probe_contract() {
    use mimop_cortex_m::{bmp::Target, debug::DapTarget};
    let mut t = Target::new(System::default());
    assert_eq!(Target::<System>::ap(1).unwrap().idr, 0x02880000);
    assert_eq!(t.ap_register(1, 12, None), Some(Ok(1)));
    let mut v = [0; 4];
    for (a, x) in [
        (0x10000010, 4096),
        (0x10000014, 256),
        (0x10000100, 0x52840),
        (0x4001e400, 1),
    ] {
        assert!(t.read(0, a, &mut v));
        assert_eq!(u32::from_le_bytes(v), x);
    }
    assert!(t.write(0, 0x4001e504, &1u32.to_le_bytes()));
    assert!(t.write(0, 0, &[1, 2, 3, 4]));
    assert!(t.read(0, 0, &mut v));
    assert_eq!(v, [1, 2, 3, 4]);
}

use mimop_cortex_m::{bmp, debug::Ap};
impl bmp::Machine for System {
    fn fpb_enabled(&self) -> bool {
        self.bus.debugctrl >> 8 != 0
    }
    fn probe_busy(&self) -> bool {
        self.bus.erase_due.is_some()
    }
    fn dwt_trapped(&self) -> bool {
        self.scs.dwt.hit().is_some()
    }
    const DEVICE: u32 = 0;
    const CORE: u32 = 4;
    fn tick(&self) -> u64 {
        self.tick.0
    }
    fn hz(&self) -> u32 {
        64_000_000
    }
    fn failed(&self) -> bool {
        self.halt.is_some()
    }
    fn sleeping(&self) -> bool {
        self.sleep.kind.is_some()
    }
    fn warnings(&self) -> Vec<String> {
        self.halt.iter().cloned().collect()
    }
    fn software_reset(&mut self) -> bool {
        mimop::debug::DebugTarget::reset(self);
        true
    }
    fn run(&mut self, end: Tick) {
        self.run(end, |_| {})
    }
    fn mapped(&mut self, _: u8, a: u32) -> Option<u32> {
        // As read from the ROM table of an nRF52840.
        const CHIP: bmp::ChipIdentity = bmp::ChipIdentity {
            manufacturer: (2, 0x44),
            part: 8,
        };
        bmp::chip_component(CHIP, 4, a).or_else(|| self.debug_read_word(a))
    }
    fn bus_write(&mut self, a: u32, b: &[u8]) -> bool {
        if let Ok(word) = b.try_into()
            && self.bus.denied_write(a, u32::from_le_bytes(word))
        {
            return true;
        }
        self.cpu_write_sized(a, b).is_ok()
    }
    fn memory_accessible(&self, ap: u8) -> bool {
        ap == 0 && self.bus.erase_due.is_none() && !self.bus.protected()
    }
    fn ap(i: u8) -> Option<Ap> {
        match i {
            0 => Some(Ap {
                idr: 0x24770011,
                base: 0xe00ff003,
                cfg: 0,
            }),
            1 => Some(Ap {
                idr: 0x02880000,
                base: 0,
                cfg: 0,
            }),
            _ => None,
        }
    }
    fn ap_register(&mut self, i: u8, a: u16, w: Option<u32>) -> Option<Result<u32, ()>> {
        if i != 1 {
            return None;
        }
        Some(match (a, w) {
            (0xfc, None) => Ok(0x02880000),
            (0, None) => Ok(self.bus.ctrl_reset.into()),
            (0, Some(v @ 0..=1)) => {
                if v == 1 && !self.bus.ctrl_reset {
                    self.bus.soft_reset();
                    self.boot();
                    self.halt = None;
                }
                self.bus.ctrl_reset = v == 1;
                Ok(0)
            }
            (4, Some(1)) if self.bus.erase_due.is_none() => {
                self.bus.erase_due = Some(self.tick.0.saturating_add(169 * 64000));
                self.halt = None;
                Ok(0)
            }
            (4, Some(0) | None) => Ok(0),
            (8, None) => Ok(self.bus.erase_due.is_some().into()),
            (12, None) => Ok(u32::from(!self.bus.protected())),
            _ => Err(()),
        })
    }
}
impl System {
    pub fn sys_clk_hz(&self) -> u32 {
        64_000_000
    }
}

// PS §§4.5.1.5, 4.8.2. Only CTRL-AP remains available under PALL.
#[test]
fn recover_locked_device() {
    use mimop::bus::BusAccessor;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    use mimop_cortex_m::{bmp::Target, debug::DapTarget};
    let mut s = System::default();
    s.bus.load_flash(0, &[1; 4]);
    s.bus.load_sram(0, &[2; 4]);
    s.bus.write32(&(), 0x4001e504, 1).unwrap();
    s.bus.write32(&(), 0x10001208, 0).unwrap();
    s.bus.reset();
    let mut t = Target::new(s);
    let mut bytes = [0; 4];
    assert_eq!(t.ap_register(1, 12, None), Some(Ok(0)));
    assert!(!t.read(0, 0, &mut bytes));
    assert!(!t.write(0, 0x20000000, &[1; 4]));
    assert_eq!(t.ap_register(1, 4, Some(1)), Some(Ok(0)));
    assert_eq!(t.ap_register(1, 8, None), Some(Ok(1)));
    let mut s = t.into_system();
    s.run(Tick(169 * 64000 - 1), |_| {});
    let mut t = Target::new(s);
    assert_eq!(t.ap_register(1, 8, None), Some(Ok(1)));
    assert_eq!(t.ap_register(1, 12, None), Some(Ok(0)));
    let mut s = t.into_system();
    s.run(Tick(169 * 64000), |_| {});
    let mut t = Target::new(s);
    assert_eq!(t.ap_register(1, 8, None), Some(Ok(0)));
    assert_eq!(t.ap_register(1, 12, None), Some(Ok(1)));
    assert!(t.read(0, 0, &mut bytes));
    assert_eq!(bytes, [255; 4]);
    assert!(t.read(0, 0x20000000, &mut bytes));
    assert_eq!(bytes, [0; 4]);
}

// PS §4.8 and CMSIS core_cm4.h DWT_Type, DWT_FUNCTION_MATCHED.
#[test]
fn dwt_contract() {
    use mimop::debug::DebugTarget;
    for (func, addr, op) in [
        (4, 0, 0xbf00u16),
        (5, 0x20000000, 0x6801),
        (6, 0x20000000, 0x6001),
        (7, 0x20000000, 0x6801),
        (0x84, 1, 0xbf00),
    ] {
        let mut s = System::default();
        s.bus.flash[..2].copy_from_slice(&op.to_le_bytes());
        s.write_register(0, 0, 0x20000000);
        for (a, v) in [
            (0xe000edfc, 1u32 << 24),
            (0xe0001000, 1),
            (0xe0001020, addr),
            (0xe0001024, 2),
            (0xe0001028, func),
        ] {
            s.cpu_write_sized(a, &v.to_le_bytes()).unwrap();
        }
        assert_eq!(s.debug_read_word(0xe0001000), Some(0x40000001));
        s.run_until_stop(Tick(1));
        assert_eq!(s.debug_read_word(0xe0001028), Some(func | 1 << 24));
        assert_eq!(s.debug_read_word(0xe0001028), Some(func));
    }
}

// PS §4.8. Host watchpoints share the four physical comparators.
#[test]
fn debugger_watch_contract() {
    use mimop::debug::{DebugTarget, StopReason};
    for (f, op) in [(5, 0x6801u16), (6, 0x6001), (7, 0x6001)] {
        let mut s = System::default();
        s.bus.flash[..2].copy_from_slice(&op.to_le_bytes());
        s.write_register(0, 0, 0x20000000);
        assert!(s.scs.dwt.watch(0x20000000, 4, f, true));
        assert_eq!(s.run_until_stop(Tick(5)), StopReason::Breakpoint(2));
        assert_eq!(s.scs.dwt.hit(), Some((0x20000000, f)));
        // The debugger still owns its comparator after a restore.
        let meta = mimop::state::StateMeta {
            id: "test",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        };
        let codec = mimop::state::StateCodec::Postcard;
        let saved = mimop::state::encode_state_with(meta, &s, codec).unwrap();
        let (_, mut s) = mimop::state::decode_state::<System>(&saved, "test", 1).unwrap();
        assert!(s.scs.dwt.watch(0x20000000, 4, f, false));
        assert_eq!(s.scs.dwt.hit(), None);
    }
}

// PS §§4.8.5, 5.4.3.24. CMSIS core_cm4.h ITM_Type, TPI_Type.
// Arm DDI0553B.n F1.2.10 and F1.2.2. probe-rs component/dwt.rs uses FUNCTION=3.
#[test]
fn swo_packets() {
    let mut s = System::default();
    for (a, v) in [
        (0x4000055c, 0x10000u32),
        (0xe000edfc, 1 << 24),
        (0xe0040010, 1),
        (0xe00400f0, 2),
        (0xe0000e80, 9),
        (0xe0000e00, 2),
        (0xe0001020, 0x20000000),
        (0xe0001028, 3),
    ] {
        s.cpu_write_sized(a, &v.to_le_bytes()).unwrap();
    }
    s.cpu_write_sized(0xe0000004, &[42]).unwrap();
    assert_eq!(s.bus.outputs().1 >> 32 & 1, 0);
    s.bus.flash[..4].copy_from_slice(&[1, 0x60, 0x30, 0xbf]);
    use mimop::debug::DebugTarget;
    s.write_register(0, 0, 0x20000000);
    s.write_register(0, 1, 0x12345678);
    s.run(Tick(39), |_| {});
    assert!(s.bus.take_swo().is_empty());
    s.run(Tick(280), |_| {});
    assert_eq!(s.bus.take_swo(), [9, 42, 0x8f, 0x78, 0x56, 0x34, 0x12]);
}

// PS §6.13. Only the CPU triggers MWU, even when MEM-AP uses the same MMIO register.
#[test]
fn debugger_does_not_trip_mwu() {
    use mimop::bus::BusAccessor;
    let mut s = System::default();
    let m = 0x40020000;
    for (o, v) in [(0x6c8, 1 << 8), (0x514, 3 << 24)] {
        s.bus.write32(&(), m + o, v).unwrap();
    }
    assert!(s.debug_read_word(0x40008510).is_some());
    s.cpu_write_sized(0x40008510, &0u32.to_le_bytes()).unwrap();
    assert_eq!(s.bus.next_event(), None);
    s.bus.read32(&(), 0x40008510).unwrap();
    assert_eq!(s.bus.next_event(), Some(Tick(2)));
}

// PS §4.8.2. CTRL-AP recovery runs independently of core debug halt.
#[test]
fn halted_probe_recovery() {
    use mimop::debug::DebugTarget;
    use mimop_cortex_m::bmp::{DapTarget, DebugExecution, Target};
    let mut s = System::default();
    s.halt(0);
    let mut t = Target::new(s);
    assert_eq!(t.ap_register(1, 4, Some(1)), Some(Ok(0)));
    while t.poll() {}
    assert_eq!(t.ap_register(1, 8, None), Some(Ok(0)));
    assert_eq!(t.system().tick, Tick(169 * 64000));
    assert_eq!(t.system().executed, 0);
}

// PS §4.5.1.7. DEBUGCTRL suppresses trace and ignores FPB writes after reset.
#[test]
fn debugctrl_gates_itm_and_fpb() {
    use mimop::bus::BusAccessor;
    use mimop_cortex_m::bmp::{DapTarget, Target};
    let mut s = System::default();
    s.bus.write32(&(), 0x4001e504, 1).unwrap();
    s.bus.write32(&(), 0x10001210, 0xffff0000).unwrap();
    s.bus.reset();
    for (a, v) in [
        (0x4000055c, 0x10000u32),
        (0xe000edfc, 1 << 24),
        (0xe00400f0, 2),
        (0xe0000e80, 1),
        (0xe0000e00, 2),
    ] {
        s.cpu_write_sized(a, &v.to_le_bytes()).unwrap();
    }
    s.cpu_write_sized(0xe0000004, &[42]).unwrap();
    assert_eq!(s.bus.next_event(), None);
    let mut t = Target::new(s);
    for (a, v) in [(0xe0002000, 3u32), (0xe0002008, 0x40000001)] {
        assert!(t.write(0, a, &v.to_le_bytes()));
        let mut bytes = [0; 4];
        assert!(t.read(0, a, &mut bytes));
        assert_eq!(bytes[0] & 1, 0);
    }
}

// PS §4.8.5, CMSIS DWT_CTRL_EXCTRCENA and Arm DDI0553B.n F1.2.6.
#[test]
fn swo_exception_packets() {
    let mut s = System::default();
    s.cpu.set_sp_main(0x20001000);
    s.bus.flash[44..48].copy_from_slice(&0x101u32.to_le_bytes());
    for (a, v) in [
        (0x4000055c, 0x10000u32),
        (0xe000edfc, 1 << 24),
        (0xe00400f0, 2),
        (0xe0000e80, 9),
        (0xe0001000, 1 << 16),
    ] {
        s.cpu_write_sized(a, &v.to_le_bytes()).unwrap();
    }
    exception::take(&mut s.cpu, &mut s.bus, &mut s.scs, 11).unwrap();
    s.cpu.set_pc(0xfffffff9);
    exception::return_from(&mut s.cpu, &mut s.bus, &mut s.scs, 0x100).unwrap();
    s.bus.set_now(Tick(180));
    assert_eq!(s.bus.take_swo(), [14, 11, 16, 14, 11, 32, 14, 0, 48]);
}

// PS §4.8.5, Arm DDI0553B.n B13.1 and F1.2.8–9, 11–12, 16.
// probe-rs 0.32 component/{itm,dwt}.rs selects SYNCTAP=1 and GTSFREQ=2.
#[test]
fn swo_protocol_packets() {
    let mut s = System::default();
    for (a, v) in [
        (0x4000055c, 0x10000u32),
        (0xe000edfc, 1 << 24),
        (0xe00400f0, 2),
        (0xe0001000, 0x401),
        (0xe0000e80, 0xd080f),
        (0xe0000e00, 2),
    ] {
        s.cpu_write_sized(a, &v.to_le_bytes()).unwrap();
    }
    s.tick = Tick(3);
    s.sync();
    s.cpu_write_sized(0xe0000004, &[42]).unwrap();
    s.tick = Tick(260);
    s.sync();
    s.cpu_write_sized(0xe0000004, &[43]).unwrap();
    s.tick = Tick(600);
    s.sync();
    assert_eq!(
        s.bus.take_swo(),
        [
            0, 0, 0, 0, 0, 128, 9, 42, 0x94, 0x83, 0x80, 0x80, 0x40, 0xb4, 0x80, 0x80, 0x80, 0x80,
            0x80, 0, 0x30, 9, 43, 0xc0, 0x81, 2,
        ]
    );
    s.cpu_write_sized(0xe0001004, &0x00ffffffu32.to_le_bytes())
        .unwrap();
    s.sync();
    s.tick = Tick(601);
    s.sync();
    s.tick = Tick(721);
    s.sync();
    assert_eq!(s.bus.take_swo(), [0, 0, 0, 0, 0, 128]);
}

// DDI 0403E B1.5.6 and B1.5.14: the vector, the fault status and the stacked address.
#[test]
fn instructions_raise_their_exceptions() {
    for (code, vector, status, resumes_at) in [
        (0xdf00u16, 11u32, 0u32, 0x42u32), // svc #0
        (0xde00, 6, 1 << 16, 0x40),        // udf #0
        (0xfbb0, 6, 1 << 25, 0x40),        // udiv r1, r0, r1 by zero
        (0x6801, 6, 1 << 24, 0x40),        // ldr r1, [r0] at an odd address
    ] {
        let mut s = System::default();
        s.cpu.set_sp_main(0x20001000);
        s.cpu.set_pc(0x40);
        s.bus.flash[0x40..0x42].copy_from_slice(&code.to_le_bytes());
        s.bus.flash[0x42..0x44].copy_from_slice(&0xf1f1u16.to_le_bytes());
        for n in 1..16 {
            s.bus.flash[n * 4..n * 4 + 4]
                .copy_from_slice(&((0x100 + 4 * n as u32) | 1).to_le_bytes());
        }
        for n in 0..16 {
            s.bus.flash[0x100 + 4 * n..][..2].copy_from_slice(&0xe7feu16.to_le_bytes());
        }
        s.cpu.write_reg(0, 0x20000001);
        for (address, value) in [(0xe000ed24u32, 7u32 << 16), (0xe000ed14, 1 << 9 | 3 << 3)] {
            s.cpu_write_sized(address, &value.to_le_bytes()).unwrap();
        }
        s.run(Tick(20), |_| {});
        assert_eq!(s.halt, None, "{code:#06x}");
        assert_eq!(s.cpu.pc(), 0x100 + 4 * vector, "{code:#06x}");
        let frame = s.bus.peek(0x20001000 - 32 + 24, 4).unwrap();
        assert_eq!(frame, resumes_at, "{code:#06x}");
        let cfsr = s.scs.read(0xe000ed28).unwrap();
        assert_eq!(cfsr, status, "{code:#06x}");
    }
}

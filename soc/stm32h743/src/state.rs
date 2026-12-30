//! STM32H743 architectural state excludes execution hints and derived deadlines.
use crate::{bus::Stm32h743Bus, cpu::CpuState, scs::Scs, sleep::SleepState};
use mimop_core::{
    board::FaultPolicy,
    op_limits::{OpLimitPolicy, OpLimitState},
    time::Tick,
};

pub const STM32H743_STATE_SCHEMA_VERSION: u32 = 21;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Stm32h743State {
    pub(crate) cpu: CpuState,
    pub(crate) lenient_mmio: Option<mimop_core::lenient_mmio::LenientMmioState>,
    pub(crate) bus: Stm32h743Bus,
    pub(crate) scs: Scs,
    pub(crate) tick: Tick,
    pub(crate) halt: Option<String>,
    pub(crate) executed: u64,
    pub(crate) fault_policy: FaultPolicy,
    pub(crate) sleep: SleepState,
    pub(crate) op_limit_policy: OpLimitPolicy,
    pub(crate) op_limit_warnings: OpLimitState,
}

impl Stm32h743State {
    pub fn part(&self) -> crate::Part {
        self.bus.part()
    }
    pub fn package(&self) -> crate::Package {
        self.bus.package()
    }
    pub fn hse_hz(&self) -> Option<u32> {
        self.bus.rcc().input().0
    }
}

impl mimop_core::state::RestoreState for Stm32h743State {
    fn validate_restored(&self) -> Result<(), mimop_core::state::StateError> {
        let mut nvic = self.scs.nvic.clone();
        nvic.configure_optional_irq(self.part() == crate::Part::H753);
        if !nvic.valid_geometry() {
            return Err(mimop_core::state::StateError::InvalidState(
                "NVIC state incompatible with STM32 part".into(),
            ));
        }
        self.scs
            .mpu()
            .expect("H743 MPU")
            .validate()
            .map_err(|reason| mimop_core::state::StateError::InvalidState(reason.into()))?;
        if (self.bus.power == crate::sleep::PowerState::Run) != self.sleep.kind.is_none() {
            return Err(mimop_core::state::StateError::InvalidState(
                "STM32H743 sleep and power state disagree".into(),
            ));
        }
        self.bus.validate_usb()?;
        self.bus.validate(self.tick)?;
        mimop_cortex_m::mainline::system::validate_monitor(&self.cpu)
    }

    fn rebuild_caches(&mut self) {
        self.scs
            .nvic
            .configure_optional_irq(self.part() == crate::Part::H753);
        for timer in &mut self.bus.tim {
            timer.rebuild_caches();
        }
        self.bus.flash_if.rebuild_caches();
        self.bus.rebuild_adc();
        self.bus.restore_usb();
        self.bus.rebuild_links();
        self.bus.rebuild_routes_restored();
        self.bus.lines_dirty = true;
        self.bus.eth_line_dirty = true;
        self.bus.usart_lines_dirty = true;
    }
}

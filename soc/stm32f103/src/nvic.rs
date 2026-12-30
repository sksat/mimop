//! STM32F103 NVIC register state (DDI 0403E B3.4; RM0008 Table 63).
use mimop_cortex_m::mainline::nvic::NvicGeometry;

/// Medium-density parts implement WWDG through USBWakeUp without gaps (RM0008 Table 63).
pub const IRQ_COUNT: usize = 43;
pub const IMPLEMENTED: [u32; 2] = [u32::MAX, 0x7ff];

/// STM32F103 external interrupt geometry (RM0008 Table 63).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f103Irqs;

impl NvicGeometry for Stm32f103Irqs {
    type Words = [u32; 2];
    type Priorities = [u8; IRQ_COUNT];
    const IRQ_COUNT: usize = IRQ_COUNT;
    // PM0056 §4.3.7
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] = &IMPLEMENTED;
}

/// Model ISER, ICER, ISPR, ICPR, IABR, IPR and STIR for RM0008 Table 63 positions (DDI 0403E B3.4).
pub type Nvic = mimop_cortex_m::mainline::nvic::Nvic<Stm32f103Irqs>;
/// Raw NVIC register and line state at a snapshot boundary (DDI 0403E B3.4).
pub type NvicState = mimop_cortex_m::mainline::nvic::NvicState<Stm32f103Irqs>;

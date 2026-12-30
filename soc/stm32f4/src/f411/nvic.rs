//! STM32F411 NVIC register state (DDI 0403E B3.4; RM0383 Table 37).
use mimop_cortex_m::mainline::nvic::NvicGeometry;

/// External interrupt vector positions 0..86, including reserved gaps (RM0383 Table 37).
pub const IRQ_COUNT: usize = 86;
/// The 57 implemented positions include FPU position 81 (RM0383 Table 37); FPSCR sources are not wired.
pub const IMPLEMENTED: [u32; 3] = [0xff87_ffff, 0x1f0e_877f, 0x0032_03f8];

/// STM32F411 external interrupt geometry (RM0383 Table 37).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f411Irqs;

impl NvicGeometry for Stm32f411Irqs {
    type Words = [u32; 3];
    type Priorities = [u8; IRQ_COUNT];
    const IRQ_COUNT: usize = IRQ_COUNT;
    // PM0214 §4.3.7
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] = &IMPLEMENTED;
}

/// Model ISER, ICER, ISPR, ICPR, IABR, IPR and STIR for RM0383 Table 37 positions (DDI 0403E B3.4).
pub type Nvic = mimop_cortex_m::mainline::nvic::Nvic<Stm32f411Irqs>;
/// Raw NVIC register and line state at a snapshot boundary (DDI 0403E B3.4).
pub type NvicState = mimop_cortex_m::mainline::nvic::NvicState<Stm32f411Irqs>;

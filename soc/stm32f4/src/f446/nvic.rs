//! RM0390 Table 38 extends through FMPI2C1 error at position 96.
use mimop_cortex_m::mainline::nvic::NvicGeometry;

/// External interrupt slots including reserved positions.
pub const IRQ_COUNT: usize = 97;
/// Implemented IRQ bits in each NVIC word (RM0390 Table 38).
pub const IMPLEMENTED: [u32; 4] = [0xffff_ffff, 0x9fff_ffff, 0xf892_7fff, 1];

/// STM32F446 interrupt geometry with four implemented priority bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stm32f446Irqs;
impl NvicGeometry for Stm32f446Irqs {
    type Words = [u32; 4];
    type Priorities = [u8; IRQ_COUNT];
    const IRQ_COUNT: usize = IRQ_COUNT;
    const PRIORITY_BITS: u32 = 4;
    const IMPLEMENTED: &'static [u32] = &IMPLEMENTED;
}
pub type Nvic = mimop_cortex_m::mainline::nvic::Nvic<Stm32f446Irqs>;
pub type NvicState = mimop_cortex_m::mainline::nvic::NvicState<Stm32f446Irqs>;

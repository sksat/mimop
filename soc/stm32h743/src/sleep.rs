//! ARMv7-M event register and sleep state (DDI 0403E B1.5.17-B1.5.19).
pub use mimop_cortex_m::mainline::sleep::SleepKind;
pub(crate) type SleepState = mimop_cortex_m::mainline::sleep::SleepState<crate::chip::Stm32h743>;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerState {
    Run,
    Sleep,
    Stop,
    StopRunD3,
    Standby,
}
impl PowerState {
    pub(crate) fn deep(self) -> bool {
        matches!(self, Self::Stop | Self::StopRunD3 | Self::Standby)
    }
}

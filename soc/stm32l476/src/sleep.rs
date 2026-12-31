//! ARMv7-M event register and sleep state (DDI 0403E B1.5.17-B1.5.19).
pub use mimop_cortex_m::v7m::sleep::SleepKind;
pub(crate) type SleepState = mimop_cortex_m::v7m::sleep::SleepState<crate::chip::Stm32l476>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StopMode {
    Stop0,
    Stop1,
    Stop2,
    Standby,
    Shutdown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PowerState {
    Run,
    Sleep,
    Stop { mode: StopMode },
}
impl PowerState {
    pub fn shutdown(self) -> bool {
        matches!(
            self,
            Self::Stop {
                mode: StopMode::Shutdown
            }
        )
    }
    pub fn resets(self) -> bool {
        self.shutdown()
            || matches!(
                self,
                Self::Stop {
                    mode: StopMode::Standby
                }
            )
    }
    pub fn stopped(self) -> bool {
        matches!(self, Self::Stop { .. })
    }
}

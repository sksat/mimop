//! Reset-on-wake domains bypass the core event register and NVIC.
use super::ip::ResetCause;
use mimop::time::Tick;

#[test]
fn reset_priority() {
    assert_eq!(reset(true, true), Some(ResetCause::Iwdg));
    assert_eq!(reset(false, true), Some(ResetCause::DeepWake));
    assert_eq!(reset(false, false), None);
    assert_eq!(deadline(Some(Tick(30)), Some(20)), Some(Tick(20)));
    assert_eq!(deadline(None, None), None);
}

pub fn reset(watchdog: bool, wake: bool) -> Option<ResetCause> {
    if watchdog {
        Some(ResetCause::Iwdg)
    } else {
        wake.then_some(ResetCause::DeepWake)
    }
}

pub fn deadline(rtc: Option<Tick>, watchdog: Option<u64>) -> Option<Tick> {
    rtc.into_iter().chain(watchdog.map(Tick)).min()
}

/// WKUP senses the physical pin even when analog mode disconnects GPIO IDR.
pub fn wake_levels(mut levels: u16, inputs: [Option<bool>; 16]) -> u16 {
    for (i, input) in inputs.into_iter().enumerate() {
        if let Some(high) = input {
            levels = (levels & !(1 << i)) | (u16::from(high) << i);
        }
    }
    levels
}

/// Programmable voltage detector with its hysteresis. The supply comes from the host.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoltageDetector {
    vdd_mv: u32,
    low: bool,
}
impl Default for VoltageDetector {
    fn default() -> Self {
        Self {
            vdd_mv: 3300,
            low: false,
        }
    }
}
impl VoltageDetector {
    pub fn vdd_mv(&self) -> u32 {
        self.vdd_mv
    }
    pub fn set_vdd_mv(&mut self, mv: u32) {
        self.vdd_mv = mv;
    }
    /// PVDO, high while the supply is below the threshold.
    pub fn output(&self) -> bool {
        self.low
    }
    /// Compare a voltage with a falling and a rising threshold, and report a
    /// change of the output. No window means a disabled detector.
    pub fn compare(&mut self, mv: u32, window: Option<[u32; 2]>) -> bool {
        let low = window.is_some_and(|[fall, rise]| mv < if self.low { rise } else { fall });
        std::mem::replace(&mut self.low, low) != low
    }
}

#[cfg(test)]
mod voltage_detector {
    use super::VoltageDetector;

    #[test]
    fn output_changes_at_both_edges_of_the_window() {
        let window = Some([2500, 2600]);
        let mut d = VoltageDetector::default();
        for (mv, changed, low) in [
            (2500, false, false),
            (2499, true, true),
            (2599, false, true),
            (2600, true, false),
        ] {
            assert_eq!(d.compare(mv, window), changed, "{mv}");
            assert_eq!(d.output(), low, "{mv}");
        }
        d.compare(0, window);
        assert!(d.compare(0, None));
        assert!(!d.output());
    }
}

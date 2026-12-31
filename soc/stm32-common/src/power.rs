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

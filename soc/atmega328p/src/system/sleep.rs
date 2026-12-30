use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SleepMode {
    Idle,
    AdcNoiseReduction,
    PowerDown,
    PowerSave,
    Standby,
    ExtendedStandby,
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Power {
    pub(super) smcr: u8,
    pub(super) prr: u8,
    bod_change: u64,
    bod_active: u64,
    mode: Option<SleepMode>,
    bod_off: bool,
    ready: Option<u64>,
    wake_vector: Option<u32>,
}

impl Power {
    pub(super) fn write_bod(&mut self, v: u8, now: u64) {
        if v & 0x60 == 0x60 {
            self.bod_change = now + 4;
        } else if self.bod_change != 0 && now <= self.bod_change {
            self.bod_change = 0;
            self.bod_active = if v & 0x40 != 0 { now + 3 } else { 0 };
        }
    }
}
impl Atmega328pSystem {
    pub(super) fn mcucr(&self) -> u8 {
        let now = self.current_tick.0;
        self.flash_controller.mcucr(now)
            | if now < self.power.bod_change {
                0x60
            } else if now < self.power.bod_active {
                0x40
            } else {
                0
            }
    }
    pub fn sleep_mode(&self) -> Option<SleepMode> {
        self.power.mode
    }
    pub fn wake_vector(&self) -> Option<u32> {
        self.power.wake_vector
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_bod_and_resume() {
        let mut s = Atmega328pSystem::new();
        s.power.write_bod(0x60, 1);
        s.power.write_bod(0x40, 6);
        assert_eq!(s.power.bod_active, 0);
        s.power.write_bod(0x60, 7);
        s.power.write_bod(0x40, 11);
        for now in 11..=14 {
            s.current_tick = Tick(now);
            assert_eq!(s.mcucr() & 64 != 0, now < 14);
        }
        s.power.mode = Some(SleepMode::PowerDown);
        for ready in [None, Some(17000)] {
            s.power.ready = ready;
            let copy = s.fork().unwrap();
            assert_eq!(copy.sleep_mode(), s.sleep_mode());
            assert_eq!(copy.power.ready, ready);
        }
    }
}

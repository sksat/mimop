//! RP2040 watchdog register state (§4.7 WATCHDOG).
//! CTRL countdown and reset effects are deferred; TIMER keeps its independent 1 MHz clock.

use crate::bus::WriteKind;

#[derive(Debug, Clone, Copy)]
pub struct Watchdog {
    ctrl: u32,
    load: u32,
    reason: u32,
    scratch: [u32; 8],
    tick: u32,
}
impl Default for Watchdog {
    fn default() -> Self {
        Self {
            ctrl: 0,
            load: 0,
            reason: 0,
            scratch: [0; 8],
            tick: 0x200,
        }
    }
}
impl Watchdog {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(addr: u32) -> bool {
        (0x4005_8000..0x4005_9000).contains(&addr)
    }
    pub fn tick_configured(&self) -> bool {
        self.tick & 0x200 != 0 && self.tick & 0x1ff != 0
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.ctrl,
            4 => self.load,
            8 => self.reason,
            0x0c..=0x28 if offset & 3 == 0 => self.scratch[((offset - 0x0c) / 4) as usize],
            0x2c => self.tick | (u32::from(self.tick & 0x200 != 0) << 10),
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        match offset {
            0 => self.ctrl = kind.apply(self.ctrl, value) & 0xff00_0000,
            4 => self.load = kind.apply(self.load, value) & 0x00ff_ffff,
            0x0c..=0x28 if offset & 3 == 0 => {
                let reg = &mut self.scratch[((offset - 0x0c) / 4) as usize];
                *reg = kind.apply(*reg, value);
            }
            0x2c => self.tick = kind.apply(self.tick, value) & 0x3ff,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tick_running_follows_enable_and_aliases() {
        let mut w = Watchdog::new();
        assert_eq!(w.read(0x2c), 0x600);
        w.write(0x2c, 1, WriteKind::Set);
        assert_eq!(w.read(0x2c), 0x601);
        w.write(0x2c, 0x200, WriteKind::Clr);
        assert_eq!(w.read(0x2c), 1);
    }
}

use super::*;

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
enum State {
    #[default]
    On,
    Requested,
    Off,
    Emulated,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Power {
    state: State,
    gp: [u8; 2],
    ram: [u32; 9],
    pub(crate) gated: u32,
    vbus_edge: bool,
    sleeping: bool,
}
impl Default for Power {
    fn default() -> Self {
        Self {
            state: State::On,
            gp: [0; 2],
            ram: [0xffff; 9],
            gated: 0,
            vbus_edge: false,
            sleeping: false,
        }
    }
}
impl Power {
    pub fn dma<'a>(&'a self, bytes: &'a mut [u8]) -> Dma<'a> {
        Dma { bytes, power: self }
    }
    pub(crate) fn accessible(&self, i: usize, len: usize) -> bool {
        if self.gated == 0 || len == 0 {
            return true;
        }
        let section = |x: usize| {
            if x < 65536 {
                x / 4096
            } else {
                16 + (x - 65536) / 32768
            }
        };
        i < 262144 && (section(i)..=section(i + len - 1)).all(|s| self.gated & (1 << s) == 0)
    }

    pub(crate) fn access(&mut self, ram: &mut [u8], o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0x500 if w.is_some() => {
                if w == Some(1) {
                    self.state = State::Requested;
                }
                Some(0)
            }
            0x51c | 0x520 => {
                let r = &mut self.gp[usize::from(o == 0x520)];
                if let Some(v) = w {
                    *r = v as u8
                }
                Some((*r).into())
            }
            0x900..=0x988 => {
                let i = ((o - 0x900) / 16) as usize;
                let r = &mut self.ram[i];
                let mask = if i == 8 { 63 } else { 3 };
                if let Some(v) = w {
                    let new = match o % 16 {
                        0 => v,
                        4 => *r | v,
                        8 => *r & !v,
                        _ => return None,
                    };
                    let shift = i * 2;
                    self.gated = (self.gated & !(mask << shift)) | ((!new & mask) << shift);
                    let lost = !new & !(new >> 16) & mask;
                    for bit in 0..mask.count_ones() as usize {
                        if lost & (1 << bit) != 0 {
                            let len = if i == 8 { 32768 } else { 4096 };
                            let start = i * 8192 + bit * len;
                            ram[start..start + len].fill(0);
                        }
                    }
                    *r = new;
                }
                (o % 16 != 12).then_some(*r)
            }
            _ => None,
        }
    }
}
impl Bus {
    pub(crate) fn off_mode(&self) -> bool {
        matches!(self.power.state, State::Off | State::Emulated)
    }
    pub fn powered_down(&self) -> bool {
        self.power.state == State::Off
    }
    pub fn vbus_rise(&mut self) {
        if matches!(self.power.state, State::Off | State::Emulated) {
            self.power.vbus_edge = true;
        }
    }
    fn retained_reset(&mut self, reason: u32, gpio: bool) {
        let mut power = std::mem::take(&mut self.power);
        power.state = State::On;
        power.vbus_edge = false;
        power.sleeping = false;
        let ports = gpio.then(|| std::mem::take(&mut self.ports));
        let source = self.clock.retained_source();
        self.reset();
        self.clock.restore_source(source);
        self.power = power;
        self.resetreas |= reason;
        if let Some(ports) = ports {
            self.ports = ports;
            self.resolve();
            self.events.clear();
        }
    }
    pub fn soft_reset(&mut self) {
        self.retained_reset(4, false)
    }
    pub fn pin_reset(&mut self) {
        self.reset();
        self.resetreas |= 1;
    }
    /// Whether the system is on and out of reset, so that the CPU can run.
    pub fn running(&self) -> bool {
        self.power.state == State::On && !self.reset_held()
    }
    #[inline]
    pub fn power_transition(&mut self, debug: bool, tick: u64) -> bool {
        self.power.state != State::On && self.leave_or_enter_off(debug, tick)
    }
    #[cold]
    fn leave_or_enter_off(&mut self, debug: bool, tick: u64) -> bool {
        if self.power.state == State::Requested {
            if debug {
                self.power.state = State::Emulated;
            } else {
                let sense = self.nfct.sense;
                let lp = (self.comp.enable == 1).then(|| std::mem::take(&mut self.comp));
                self.retained_reset(0, true);
                self.nfct.sense = sense;
                if let Some(c) = lp {
                    self.comp = c;
                }
                self.power.state = State::Off;
                let (small, large) = self.ram.split_at_mut(65536);
                for (i, section) in small.as_chunks_mut::<4096>().0.iter_mut().enumerate() {
                    if self.power.ram[i / 2] & (1 << (16 + i % 2)) == 0 {
                        section.fill(0)
                    }
                }
                for (i, section) in large.as_chunks_mut::<32768>().0.iter_mut().enumerate() {
                    if self.power.ram[8] & (1 << (16 + i)) == 0 {
                        section.fill(0)
                    }
                }
            }
        }
        let reason = (u32::from(self.detect != 0) << 16)
            | (u32::from(self.nfct.sense && self.nfct.field) << 19)
            | (u32::from(self.analog_wake.is_some_and(|due| due <= tick)) << 17)
            | (u32::from(self.power.vbus_edge) << 20)
            | (u32::from(debug && self.powered_down()) << 18);
        if reason == 0 {
            return false;
        }
        self.retained_reset(reason, true);
        true
    }
}

impl Bus {
    /// Supply measured at VDD, plus VDDH in high voltage mode (millivolts).
    pub fn set_supply_mv(&mut self, vdd: u16, vddh: Option<u16>) {
        self.supply = (vdd, vddh);
        self.regulated = false;
        self.check_supply();
        self.analog_changed();
        self.propagate();
    }
    pub(crate) fn pof_config(&mut self, w: Option<u32>) -> Option<u32> {
        if let Some(v) = w {
            if v & !0xf1f != 0 || v & 1 != 0 && v & 30 < 8 {
                return None;
            }
            if self.pofcon != v {
                self.pofcon = v;
                self.low_supply = [false; 2];
                self.check_supply();
            }
        }
        Some(self.pofcon)
    }
    pub(crate) fn cpu_sleep(&mut self, sleep: bool) {
        self.watchdog_sleep(sleep);
        self.power.sleeping = sleep;
        if !sleep {
            self.check_supply();
            self.propagate();
        }
    }
    fn hf_requested(&self) -> bool {
        !self.power.sleeping
            || self.clock.active[0]
            || self.clock.due[0].is_some()
            || (self.clock.active[1] && self.clock.retained_source() & 3 == 2)
            || self.uart.iter().any(|u| u.requests_hf())
            || self.i2s.requests_hf()
            || self.adc.requests_hf()
            || self.radio.requests_hf()
            || self.trace.due.is_some()
            || self.qspi.xip_due.is_some()
            || self.serial_due.iter().any(Option::is_some)
            || self
                .timers
                .iter()
                .enumerate()
                .any(|(i, t)| t.deadline(channels(i)).is_some())
            || [
                self.pdm.signal.due,
                self.ecb.signal.due,
                self.crypto.signal.due,
                self.qspi.signal.due,
                self.nvmc.due,
                self.rng.signal.due,
                self.temp.signal.due,
            ]
            .into_iter()
            .any(|d| d.is_some())
            || self.pwm.iter().any(|p| p.signal.due.is_some())
    }
    pub(super) fn check_supply(&mut self) {
        if self.off_mode() || self.pofcon & 1 == 0 || !self.hf_requested() {
            return;
        }
        let (vdd, high) = self.supply;
        let limits = [
            1300 + 100 * ((self.pofcon >> 1) & 15),
            2700 + 100 * (self.pofcon >> 8),
        ];
        let was_low = self.low_supply.contains(&true);
        for (i, mv) in [vdd, high.unwrap_or(u16::MAX)].into_iter().enumerate() {
            let margin = if self.low_supply[i] { 50 } else { 0 };
            self.low_supply[i] = u32::from(mv) < limits[i] + margin;
        }
        if !was_low && self.low_supply.contains(&true) {
            self.power_event(2)
        }
    }
}

impl Bus {
    /// Drive VDDH alone and use the nominal REG0 output for VDD.
    pub fn set_vddh_mv(&mut self, mv: u16) -> Result<(), &'static str> {
        let output = match self.uicr[0x304 / 4] & 7 {
            7 => 1800,
            v @ 0..=5 => 1800 + 300 * v as u16,
            _ => return Err("reserved REGOUT0.VOUT"),
        };
        if mv < output + 300 {
            return Err("VDDH below REGOUT0 plus 300 mV");
        }
        self.set_supply_mv(output, Some(mv));
        self.regulated = true;
        Ok(())
    }
    /// VDD in millivolts and DC/DC selection for REG0 (when present) and REG1.
    pub fn regulators(&self) -> (u16, Option<bool>, bool) {
        (
            self.supply.0,
            self.supply.1.map(|_| self.clock.dcdc[1] != 0),
            self.clock.dcdc[0] != 0,
        )
    }
}

pub(crate) struct Dma<'a> {
    pub bytes: &'a mut [u8],
    pub power: &'a Power,
}
impl Dma<'_> {
    pub fn byte(&self, i: usize) -> Option<u8> {
        Some(self.get(i..i + 1)?[0])
    }
    pub fn get(&self, r: std::ops::Range<usize>) -> Option<&[u8]> {
        self.power
            .accessible(r.start, r.len())
            .then(|| self.bytes.get(r))?
    }
    pub fn get_mut(&mut self, r: std::ops::Range<usize>) -> Option<&mut [u8]> {
        self.power
            .accessible(r.start, r.len())
            .then(|| self.bytes.get_mut(r))?
    }
}

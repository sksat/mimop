use essiun_core::time::Tick;
use serde::{Deserialize, Serialize};

mod mmd;
#[cfg(test)]
mod tests;

const AUTO: u16 = 1 << 12;
const POWER_DOWN: u16 = 1 << 11;
const RESTART: u16 = 1 << 9;
const RESET: u16 = 1 << 15;
const ENERGY: u16 = 1 << 7;
const COMPLETE: u16 = 1 << 6;
const LOSS: u16 = 1 << 4;
const ACK: u16 = 1 << 3;
const PAGE: u16 = 1 << 1;

// Model both resets as 1 ms (DS00001989A §3.8.6 pp.44–45, hardware minimum p.109).
const RESET_MS: u64 = 1;
// A real partner can take seconds. Forced and negotiated links share a fixed acquisition delay.
const LINK_MS: u64 = 100;

// DS00001989A §4.2 pp.58–80. Only stored bits belong here.
fn mask(reg: usize) -> u16 {
    match reg {
        0 => 0x7d00,
        2 | 3 | 14 | 24 => 0xffff,
        4 => 0xadff,
        7 => 0xb7ff,
        13 => 0x401f,
        16 => 0xfc03,
        17 => 0x2040,
        18 => 0xff,
        25 => 0x47ff,
        27 => 0xa800,
        30 => 0x1fe,
        _ => 0,
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
enum Phase {
    Reset(Tick),
    Down,
    NoCommonMode,
    Acquiring(Tick, u16),
    Up(u16),
}

/// Clause 22 LAN8742A with MODE=111 straps and a fixed 10/100 half/full partner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lan8742a {
    strap: u8,
    hz: u64,
    plugged: bool,
    phase: Phase,
    energy_until: Option<Tick>,
    regs: [u16; 32],
    mmd: mmd::Mmd,
    events: u16,
    lost: bool,
    page: bool,
    mode_power_down: bool,
}

fn after(now: Tick, ms: u64, hz: u64) -> Tick {
    Tick(
        now.0
            .saturating_add((u128::from(ms) * u128::from(hz)).div_ceil(1000) as u64),
    )
}

impl Lan8742a {
    /// Start just out of reset. Only PHYAD0 is strapped (§3.7.1 p.30).
    pub fn new(strap: u8, hz: u64) -> Self {
        assert!(strap <= 1 && hz != 0);
        let mut p = Self {
            strap,
            hz,
            plugged: false,
            phase: Phase::Down,
            energy_until: Some(after(Tick::ZERO, 256, hz)),
            regs: [0; 32],
            mmd: mmd::Mmd::default(),
            events: ENERGY,
            lost: false,
            page: false,
            mode_power_down: false,
        };
        p.regs[16] = 1;
        p.regs[18] = 0xe0 | u16::from(strap);
        p.regs[24] = 0xb9d;
        p.defaults();
        p
    }

    // MODE and PHYAD survive software reset (§3.7.2 table 3-4 pp.30–31).
    fn defaults(&mut self) {
        let mode = self.regs[18] >> 5;
        self.mode_power_down = mode == 6;
        self.regs[0] = match mode {
            0..=3 => ((mode & 2) << 12) | ((mode & 1) << 8),
            4 | 5 => 0x3000,
            6 => POWER_DOWN,
            _ => AUTO,
        };
        self.regs[2] = 7;
        self.regs[3] = 0xc130;
        self.regs[4] = if matches!(mode, 4 | 5) { 0x81 } else { 0x1e1 };
        self.regs[7] = 0x2000;
    }

    pub fn reset(&mut self, now: Tick) {
        let plugged = self.plugged;
        *self = Self::new(self.strap, self.hz);
        self.plugged = plugged;
        let release = after(now, RESET_MS, self.hz);
        self.phase = Phase::Reset(release);
        self.energy_until = (!plugged).then(|| after(release, 256, self.hz));
    }

    fn soft_reset(&mut self, now: Tick) {
        for r in [13, 14, 17, 30] {
            self.regs[r] = 0;
        }
        self.defaults();
        self.mmd.reset();
        self.events = 0;
        self.lost = false;
        self.page = false;
        self.phase = Phase::Reset(after(now, RESET_MS, self.hz));
    }

    pub fn tick_rate(&self) -> u64 {
        self.hz
    }

    pub fn set_tick_rate(&mut self, now: Tick, hz: u64) {
        assert_ne!(hz, 0);
        self.advance(now);
        let scale = |due: &mut Tick| {
            let remaining =
                (u128::from(due.0 - now.0) * u128::from(hz)).div_ceil(u128::from(self.hz));
            due.0 = now
                .0
                .saturating_add(u64::try_from(remaining).unwrap_or(u64::MAX));
        };
        if let Phase::Reset(due) | Phase::Acquiring(due, _) = &mut self.phase {
            scale(due);
        }
        if let Some(due) = &mut self.energy_until {
            scale(due);
        }
        self.hz = hz;
    }

    pub fn set_plugged(&mut self, plugged: bool, now: Tick) {
        self.advance(now);
        if self.plugged == plugged {
            return;
        }
        self.plugged = plugged;
        if plugged {
            if self.energy_until.take().is_none() {
                self.events |= ENERGY;
            }
        } else {
            self.energy_until = Some(after(now, 256, self.hz));
        }
        if !matches!(self.phase, Phase::Reset(_)) {
            self.restart(now);
        }
    }

    fn auto(&self) -> bool {
        self.regs[0] & AUTO != 0
    }

    fn partner(&self) -> bool {
        self.auto() && matches!(self.phase, Phase::Up(_) | Phase::NoCommonMode)
    }

    // DS00001989A §3.7.4.2 p.34, §3.8.3 pp.39–40. Both power-down modes suppress REFCLKO.
    pub fn ref_clock(&mut self, now: Tick) -> bool {
        self.advance(now);
        !self.mode_power_down
            && self.regs[0] & POWER_DOWN == 0
            && (self.regs[17] & 0x2000 == 0 || self.plugged || self.energy_until.is_some())
    }

    pub fn ref_clock_deadline(&self) -> Option<Tick> {
        if self.regs[17] & 0x2000 != 0 {
            self.energy_until
        } else {
            None
        }
    }

    fn enabled(&self) -> bool {
        self.plugged && !self.mode_power_down && self.regs[0] & POWER_DOWN == 0
    }

    // Primary interrupt flags also clear with their source (§3.6 tables 3-2/3-3 pp.28–29).
    fn clear_primary(&mut self, bits: u16) {
        if self.regs[17] & 0x40 == 0 {
            self.events &= !bits;
        }
    }

    // ALTINT requires both a write-one and an inactive source (§3.6 table 3-3 p.29).
    fn clear_alternate(&mut self, value: u16) {
        let up = matches!(self.phase, Phase::Up(_));
        let mut active = 0;
        if self.plugged || self.energy_until.is_some() {
            active |= ENERGY;
        }
        if self.partner() {
            active |= ACK;
        }
        if self.page {
            active |= PAGE;
        }
        if !up {
            active |= LOSS;
        } else if self.auto() {
            active |= COMPLETE;
        }
        self.events &= !value | active;
    }

    fn restart(&mut self, now: Tick) {
        if matches!(self.phase, Phase::Up(_)) {
            self.lost = true;
            self.events |= LOSS;
        }
        self.page = false;
        self.clear_primary(COMPLETE | ACK | PAGE);
        // Advertisement changes wait for restart (§3.2 p.23).
        self.phase = if self.enabled() {
            Phase::Acquiring(after(now, LINK_MS, self.hz), self.regs[4] & 0x1e0)
        } else {
            Phase::Down
        };
    }

    fn forced(&self) -> u16 {
        1 + ((self.regs[0] >> 13) & 1) + ((self.regs[0] >> 6) & 4)
    }

    fn advance(&mut self, now: Tick) {
        if self.energy_until.is_some_and(|due| now >= due) {
            self.energy_until = None;
            self.clear_primary(ENERGY);
        }
        if let Phase::Reset(due) = self.phase
            && now >= due
        {
            self.restart(due);
        }
        if let Phase::Acquiring(due, abilities) = self.phase
            && now >= due
        {
            let speed = if self.auto() {
                self.page = true;
                self.events |= PAGE | ACK;
                let Some((_, mode)) = [(0x100, 6), (0x80, 2), (0x40, 5), (0x20, 1)]
                    .into_iter()
                    .find(|(bit, _)| abilities & bit != 0)
                else {
                    self.phase = Phase::NoCommonMode;
                    return;
                };
                self.events |= COMPLETE;
                mode
            } else {
                self.forced()
            };
            self.phase = Phase::Up(speed);
        }
    }

    pub fn address(&self) -> u8 {
        (self.regs[18] & 31) as u8
    }

    pub fn link_up(&mut self, now: Tick) -> bool {
        self.advance(now);
        matches!(self.phase, Phase::Up(_))
    }

    fn mode(&self) -> u16 {
        match self.phase {
            Phase::Up(mode) => mode,
            _ if !self.auto() => self.forced(),
            _ => 0,
        }
    }

    /// Zero while the negotiated mode is unknown.
    pub fn speed_mbps(&mut self, now: Tick) -> u16 {
        self.advance(now);
        match self.mode() & 3 {
            1 => 10,
            2 => 100,
            _ => 0,
        }
    }

    pub fn full_duplex(&mut self, now: Tick) -> bool {
        self.advance(now);
        self.mode() & 4 != 0
    }

    pub fn loopback(&mut self, now: Tick) -> bool {
        self.advance(now);
        self.regs[0] & 0x4000 != 0
    }

    /// RMII isolation does not break the copper link (§3.8.5 p.44).
    pub fn isolated(&mut self, now: Tick) -> bool {
        self.advance(now);
        self.regs[0] & 0x400 != 0 || self.mmd.disabled()
    }

    pub fn read(&mut self, reg: u8, now: Tick) -> u16 {
        let up = self.link_up(now);
        let done = up && self.auto();
        let partner = self.partner();
        match reg {
            0 if matches!(self.phase, Phase::Reset(_)) => self.regs[0] | RESET,
            1 => {
                // IEEE 802.3 §22.2.4.2.13: a missed outage must survive recovery.
                let link = up && !self.lost;
                self.lost = false;
                self.clear_primary(LOSS);
                0x7809 | (u16::from(done) << 5) | (u16::from(link) << 2)
            }
            5 => {
                if partner {
                    0x41e1
                } else {
                    1
                }
            }
            6 => {
                self.clear_primary(PAGE);
                0x64 | (u16::from(std::mem::take(&mut self.page)) << 1) | u16::from(partner)
            }
            14 if self.regs[13] & 0x4000 != 0 => self.mmd.read(self.regs[13] & 31, self.regs[14]),
            17 => self.regs[17] | (u16::from(self.plugged || self.energy_until.is_some()) << 1),
            29 if self.regs[17] & 0x40 != 0 => self.events,
            29 => std::mem::take(&mut self.events),
            31 => 0x40 | (u16::from(done) << 12) | (self.mode() << 2),
            _ => self.regs.get(usize::from(reg)).copied().unwrap_or_default(),
        }
    }

    pub fn write(&mut self, reg: u8, value: u16, now: Tick) -> Result<(), &'static str> {
        self.advance(now);
        if matches!(self.phase, Phase::Reset(_)) {
            return Ok(());
        }
        let r = usize::from(reg);
        match r {
            0 if value & RESET != 0 => self.soft_reset(now),
            0 => {
                let changed = self.regs[0] ^ value;
                self.regs[0] = value & mask(0);
                if changed & (AUTO | POWER_DOWN) != 0
                    || (self.auto() && value & RESTART != 0)
                    || (!self.auto() && changed & 0x2100 != 0)
                {
                    self.restart(now);
                }
            }
            13 if value & 0x8000 != 0 => return Err("LAN8742A reserved MMD function"),
            14 if self.regs[13] & 0x4000 != 0 => {
                self.mmd.write(self.regs[13] & 31, self.regs[14], value)
            }
            17 if value & 0x200 != 0 => return Err("LAN8742A far loopback unsupported"),
            25 if value & 0x8000 != 0 => return Err("LAN8742A cable diagnostics unsupported"),
            29 if self.regs[17] & 0x40 != 0 => self.clear_alternate(value),
            1..=31 => self.regs[r] = value & mask(r),
            _ => return Err("LAN8742A invalid Clause 22 register"),
        }
        Ok(())
    }

    pub fn valid(&self) -> bool {
        self.strap <= 1
            && self.hz != 0
            && !(self.plugged && self.energy_until.is_some())
            && self.events & !(ENERGY | COMPLETE | ACK | PAGE | LOSS) == 0
            && self.regs.iter().enumerate().all(|(r, v)| v & !mask(r) == 0)
            && self.mmd.valid()
            && (!self.page || self.partner())
            && match self.phase {
                Phase::Reset(_) => !self.lost && !self.page && self.events & !ENERGY == 0,
                Phase::Down => !self.enabled(),
                Phase::NoCommonMode => self.enabled() && self.auto(),
                Phase::Acquiring(_, abilities) => self.enabled() && abilities & !0x1e0 == 0,
                Phase::Up(mode) => {
                    self.enabled()
                        && matches!(mode, 1 | 2 | 5 | 6)
                        && (self.auto() || self.forced() == mode)
                }
            }
    }
}

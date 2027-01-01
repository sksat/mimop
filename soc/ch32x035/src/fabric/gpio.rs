use super::*;
const CFGLR: u32 = 0;
const CFGHR: u32 = 4;
const INDR: u32 = 8;
const OUTDR: u32 = 12;
const BSHR: u32 = 16;
const BCR: u32 = 20;
const CFGXR: u32 = 28;
const BSXR: u32 = 32;
const MODE: u32 = 3;
const CNF_AF: u32 = 8;
const INPUT_FLOATING: u32 = 4;
const INPUT_PULL: u32 = 8;
const PAD_MASK: u32 = 0xffffff;
const FLOATING_RESET: u32 = 0x44444444;
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct Port {
    cfg: [u32; 3],
    pub(super) out: u32,
}

impl Default for Port {
    fn default() -> Self {
        Self {
            cfg: [FLOATING_RESET; 3],
            out: 0,
        }
    }
}

impl Port {
    pub(super) fn mode(&self, i: usize) -> u32 {
        (self.cfg[i / 8] >> (4 * (i % 8))) & 15
    }

    pub(super) fn af_output(&self, i: usize) -> bool {
        self.mode(i) & CNF_AF != 0 && self.mode(i) & MODE != 0
    }

    pub(super) fn input(&self, i: usize) -> bool {
        matches!(self.mode(i), INPUT_FLOATING | INPUT_PULL)
    }

    fn drive(&self, i: usize) -> Drive {
        let mode = self.mode(i);
        let high = self.out & (1 << i) != 0;
        const OPEN_DRAIN: u32 = 4;
        if mode == INPUT_PULL {
            if high { Drive::PullUp } else { Drive::PullDown }
        } else if mode & MODE == 0 || mode & CNF_AF != 0 || high && mode & OPEN_DRAIN != 0 {
            Drive::Floating
        } else if high {
            Drive::High
        } else {
            Drive::Low
        }
    }

    pub(super) fn access(
        &mut self,
        a: u32,
        w: Option<u32>,
        pads: &[Pad; 24],
    ) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        match a {
            CFGLR | CFGHR | CFGXR => {
                let i = if a == CFGXR { 2 } else { a as usize / 4 };
                if w.is_some() {
                    self.cfg[i] = v
                }
                Ok(self.cfg[i])
            }
            INDR if w.is_none() => Ok(pads
                .iter()
                .rev()
                .fold(0, |bits, p| bits << 1 | p.high as u32)),
            OUTDR => {
                if w.is_some() {
                    self.out = v & PAD_MASK
                }
                Ok(self.out)
            }
            BSHR | BSXR if w.is_some() => {
                let shift = if a == BSXR { 16 } else { 0 };
                self.out = ((self.out & !((v >> 16) << shift)) | ((v & 65535) << shift)) & PAD_MASK;
                Ok(0)
            }
            BCR if w.is_some() => {
                self.out &= !v;
                Ok(0)
            }
            _ => Err(format!("unsupported GPIO +{a:#x}")),
        }
    }
}

impl Fabric {
    pub(crate) fn resolve(&mut self) -> Result<(), String> {
        self.update_cmp();
        let mut af = self.serial_drives()?;
        self.spi_nss(&mut af)?;
        let selected = self.host_select();
        let peer_clock = self.peer_clock();
        self.timer_drives(&mut af)?;
        self.pioc_drives(&mut af[2])?;
        if self.ahb & usbfs::GATE != 0
            && self.afio_ctl & 128 != 0
            && !self.usb_reset
            && let Some(level) = self.usb.device.forced_lines()
        {
            for (pin, mask) in [(16, 16), (17, 32)] {
                if af[2][pin].replace(level & mask != 0).is_some() {
                    return Err("USBFS output conflict".into());
                }
            }
        }
        for (i, pin) in [1, 26, 27].into_iter().enumerate() {
            if let Some(high) = self.cmp(i, true)
                && af[pin / 24][pin % 24].replace(high).is_some()
            {
                return Err("CMP output conflict".into());
            }
        }
        for port in [PortId::A, PortId::B, PortId::C] {
            let bank = port as usize;
            for pin in 0..24 {
                let other = match (port, pin) {
                    (PortId::B, 1 | 5) if self.g8u6 => 6 - pin,
                    (PortId::C, 10 | 11 | 16 | 17) => 27 - pin,
                    _ => pin,
                };
                let drive = |n: usize| match af[bank][n] {
                    _ if port == PortId::C && n == 3 && self.reset_pad() => Drive::PullUp,
                    Some(true) => Drive::High,
                    Some(false) => Drive::Low,
                    None if port == PortId::C && self.pioc_pull_up(n) => Drive::PullUp,
                    None => self.gpio[bank].drive(n),
                };
                let local = drive(pin);
                let drives = [
                    local,
                    self.external[bank][pin],
                    drive(other),
                    self.external[bank][other],
                    if let Some((p, high)) = peer_clock
                        && p == bank * 24 + pin
                    {
                        if high { Drive::High } else { Drive::Low }
                    } else if selected == Some(bank * 24 + pin) {
                        Drive::Low
                    } else {
                        Drive::Floating
                    },
                ];
                if drives.contains(&Drive::High) && drives.contains(&Drive::Low) {
                    return Err(format!("GPIO contention P{port:?}{pin}"));
                }
                let high = drives.contains(&Drive::High)
                    || (!drives.contains(&Drive::Low)
                        && drives.contains(&Drive::PullUp)
                        && !drives.contains(&Drive::PullDown));
                let state = Pad {
                    high,
                    output_enabled: matches!(local, Drive::Low | Drive::High),
                };
                if self.pads[bank][pin] != state {
                    if self.pads[bank][pin].high != high {
                        self.exti.edge(bank, pin, high);
                        if self.gpio[bank].input(pin) {
                            for i in 0..3 {
                                if self.tim[i].enabled()
                                    && self.running(i)
                                    && let Some(c) = Self::timer_routes(self.pcfr, i)
                                        .iter()
                                        .position(|&n| n == bank * 24 + pin)
                                    && (i != 1 || c >= 3 || self.cmp(c, false).is_none())
                                {
                                    self.tim[i].capture(c, high);
                                }
                            }
                        }
                    }
                    self.pads[bank][pin] = state;
                    self.edges.push(PadEdge {
                        tick: self.now,
                        port,
                        pin,
                        state,
                        uart_bit_ticks: self.uart_period(bank, pin, true),
                        format: self.console_format(),
                    });
                }
            }
        }
        for i in 0..3 {
            if (self.tim[i].sampling() || i == 1 && self.amplifiers.ctrl[1] & 0x421 != 0)
                && self.running(i)
            {
                let [a, b, c, d] = Self::timer_routes(self.pcfr, i);
                let etr = Self::etr_route(self.pcfr, i);
                let mut levels = [a, b, c, d, etr].map(|pad| {
                    pad < 72
                        && self.gpio[pad / 24].input(pad % 24)
                        && self.pads[pad / 24][pad % 24].high
                });
                if i == 1 {
                    for (c, level) in levels[..3].iter_mut().enumerate() {
                        if let Some(high) = self.cmp(c, false) {
                            if self.tim[i].enabled() && self.tim[i].level(c) != high {
                                self.tim[i].capture(c, high);
                            }
                            *level = high;
                        }
                    }
                }
                self.tim[i].sample(levels, i == 2);
            }
        }
        let mut tripped = false;
        for i in 0..2 {
            if self.running(i) && self.tim[i].braking() {
                let pad = Self::aux_routes(self.pcfr, i)[0];
                if pad >= 72 {
                    return Err("TIM1 break pin unavailable".into());
                }
                let high = self.pads[pad / 24][pad % 24].high
                    || self.opa_brake(i) && self.tim[i].active_high_break();
                tripped |= self.tim[i].brake_pin(high);
            }
        }
        if tripped {
            return self.resolve();
        }
        if self.sample_inputs() {
            return self.resolve();
        }
        self.links();
        Ok(())
    }
}

impl Fabric {
    pub(super) fn timer_routes(pcfr: u32, i: usize) -> [usize; 4] {
        match i {
            0 => match pcfr >> 15 & 7 {
                0 | 1 => [33, 34, 35, 64],
                2 => [33, 34, 35, 36],
                3 => [48, 49, 50, 51],
                _ => [72, 72, 62, 72],
            },
            1 => match pcfr >> 18 & 7 {
                0 => [0, 1, 2, 3],
                1 => [45, 39, 2, 3],
                2 => [0, 1, 27, 28],
                3 => [45, 39, 27, 28],
                4 => [40, 41, 42, 43],
                5 => [67, 12, 13, 48],
                _ => [67, 62, 63, 48],
            },
            _ => {
                let [a, b] = [[6, 7], [28, 29], [67, 66], [3, 4]][(pcfr >> 21 & 3) as usize];
                [a, b, 72, 72]
            }
        }
    }
    // AFIO_PCFR1 routes BKIN and CH1N through CH3N separately from the main outputs.
    pub(super) fn aux_routes(pcfr: u32, i: usize) -> [usize; 4] {
        match i {
            0 => match pcfr >> 15 & 7 {
                0 | 2 => [29, 30, 31, 32],
                1 => [6, 7, 24, 25],
                3 => [52, 53, 54, 55],
                _ => [72; 4],
            },
            1 => match pcfr >> 18 & 7 {
                0 => [20, 21, 22, 23],
                1 | 3 => [9, 12, 13, 14],
                2 => [20, 51, 22, 23],
                4 => [48, 49, 50, 51],
                5 => [28, 66, 36, 27],
                _ => [28, 35, 36, 27],
            },
            _ => [72; 4],
        }
    }
    pub(super) fn etr_route(pcfr: u32, i: usize) -> usize {
        match i {
            0 => [65, 65, 66, 66, 63, 63, 63, 63][(pcfr >> 15 & 7) as usize],
            1 => [19, 18, 19, 18, 52, 2, 2, 2][(pcfr >> 18 & 7) as usize],
            _ => 72,
        }
    }
    fn timer_drives(&self, af: &mut [[Option<bool>; 24]; 3]) -> Result<(), String> {
        for (i, t) in self.tim.iter().enumerate() {
            if !t.enabled() || !self.running(i) {
                continue;
            }
            let main = Self::timer_routes(self.pcfr, i)
                .into_iter()
                .enumerate()
                .map(|(c, p)| (c, p, t.output(c, i != 2)));
            let extra = Self::aux_routes(self.pcfr, i)
                .into_iter()
                .skip(1)
                .enumerate()
                .map(|(c, p)| (c, p, t.pin_output(c, true, true)));
            for (c, pad, output) in main.chain(extra) {
                if let Some(level) = output {
                    if pad >= 72 {
                        return Err(format!("TIM{} unavailable channel {}", i + 1, c + 1));
                    }
                    let (bank, pin) = (pad / 24, pad % 24);
                    if self.gpio[bank].af_output(pin) && af[bank][pin].replace(level).is_some() {
                        return Err(format!("TIM{} conflicting alternate output", i + 1));
                    }
                }
            }
        }
        Ok(())
    }
}

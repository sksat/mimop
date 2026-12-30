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
        let af = self.serial_drives();
        for port in [PortId::A, PortId::B, PortId::C] {
            let bank = port as usize;
            for pin in 0..24 {
                let other = match (port, pin) {
                    (PortId::B, 1 | 5) if self.g8u6 => 6 - pin,
                    (PortId::C, 10 | 11 | 16 | 17) => 27 - pin,
                    _ => pin,
                };
                let drive = |n: usize| match af[bank][n] {
                    Some(true) => Drive::High,
                    Some(false) => Drive::Low,
                    None => self.gpio[bank].drive(n),
                };
                let local = drive(pin);
                let drives = [
                    local,
                    self.external[bank][pin],
                    drive(other),
                    self.external[bank][other],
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
                        self.exti.edge(bank, pin, high)
                    }
                    self.pads[bank][pin] = state;
                    self.edges.push(PadEdge {
                        tick: self.now,
                        port,
                        pin,
                        state,
                        uart_bit_ticks: self.uart_period(bank, pin, true),
                    });
                }
            }
        }
        self.sample_inputs();
        Ok(())
    }
}

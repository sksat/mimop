//! RM §§7.4–7.5, GPIO interrupt lines 0–23.
use super::*;

const INTENR: u32 = 0;
const EVENR: u32 = 4;
const RTENR: u32 = 8;
const FTENR: u32 = 12;
const SWIEVR: u32 = 16;
const INTFR: u32 = 20;
const PVD: u32 = 1 << 26;
const AWU: u32 = 1 << 27;
const USB: u32 = 1 << 28;
const PD: u32 = 1 << 29;
const LINES: u32 = 0xffffff | PVD | AWU | USB | PD;

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Exti {
    pub(super) sources: [u32; 2],
    enabled: u32,
    events: u32,
    pub(super) pulses: u32,
    rising: u32,
    falling: u32,
    software: u32,
    pending: u32,
}

impl Exti {
    pub(super) fn pd_resume(&mut self) {
        let edge = self.rising & PD;
        self.pending |= edge;
        self.pulses |= edge & self.events;
    }
    pub(super) fn usb_resume(&mut self) {
        let edge = self.rising & USB;
        self.pending |= edge;
        self.pulses |= edge & self.events;
    }
    pub(super) fn pvd(&mut self, below: bool) {
        let edge = PVD & if below { self.rising } else { self.falling };
        self.pending |= edge;
        self.pulses |= edge & self.events;
    }
    pub(super) fn awu(&mut self) {
        let edge = (self.rising | self.falling) & AWU;
        self.pending |= edge;
        self.pulses |= edge & self.events;
    }
    pub(super) fn valid(&self) -> bool {
        (self.events | self.enabled | self.rising | self.falling | self.software | self.pending)
            & !LINES
            == 0
            && self.sources[1] <= 0xffff
            && self.sources.iter().all(|v| v & (v >> 1) & 0x55555555 == 0)
    }

    pub(super) fn edge(&mut self, bank: usize, pin: usize, high: bool) {
        if (self.sources[pin / 16] >> (2 * (pin % 16))) & 3 == bank as u32 {
            // Figure 7-1: INTFR sits in front of the INTENR gate.
            let edge = (1 << pin) & if high { self.rising } else { self.falling };
            self.pending |= edge;
            self.pulses |= edge & self.events;
        }
    }

    pub(super) fn lines(&self, p: &mut Pfic) {
        if self.pending & self.enabled == 0 {
            p.release_lines(
                (1 << 17) | (1 << 20) | (1 << 21) | (1 << 40) | (1 << 41) | (1 << 46) | (1 << 50),
            );
            return;
        }
        p.line(17, self.pending & self.enabled & PVD != 0);
        p.line(50, self.pending & self.enabled & PD != 0);
        p.line(46, self.pending & self.enabled & USB != 0);
        p.line(21, self.pending & self.enabled & AWU != 0);
        for (irq, mask) in [(20, 0xff), (40, 0xff00), (41, 0xff0000)] {
            p.line(irq, self.pending & self.enabled & mask != 0)
        }
    }

    pub(super) fn access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        if v & !LINES != 0 {
            return Err(format!("unsupported EXTI lines {v:#x}"));
        }
        let reg = match a {
            INTENR => &mut self.enabled,
            EVENR => &mut self.events,
            RTENR => &mut self.rising,
            FTENR => &mut self.falling,
            SWIEVR => {
                self.pulses |= v & !self.software & self.events;
                self.pending |= v;
                &mut self.software
            }
            INTFR => {
                self.pending &= !v;
                self.software &= !v;
                return Ok(self.pending);
            }
            _ => return Err(format!("unsupported EXTI +{a:#x} bits {v:#x}")),
        };
        if let Some(value) = w {
            *reg = value
        }
        Ok(*reg)
    }
}

impl Fabric {
    pub(crate) fn external_change(&mut self, p: &mut Pfic) {
        if self.exti.pulses != 0 {
            p.signal_event()
        }
        self.adc_triggers();
        self.due = self.deadline();
        self.timer_lines(p);
        self.exti.lines(p)
    }
}

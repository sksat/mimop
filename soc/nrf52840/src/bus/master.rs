use super::*;
use crate::ip::{master::Master, serial::Context};
use mimop::components::spi_target::SpiComponent;
impl Bus {
    pub(super) fn with_master<R>(
        &mut self,
        i: usize,
        offset: Option<u32>,
        f: impl FnOnce(&mut Master, &mut Context) -> Option<R>,
    ) -> Option<R> {
        let mut c = Context {
            now: self.now,
            base: MASTER[i],
            discard: 0,
            failure: &mut self.failure,
            ram: self.power.dma(&mut self.ram),
            out: &mut self.events,
            pads: self.pads,
        };
        let m = &mut self.master[i];
        let held = m.stretching();
        let r = f(m, &mut c);
        let changed = self.serial_due[i + 2] != m.due;
        self.serial_due[i + 2] = m.due;
        self.irq_dirty |= 4 << i;
        if r.is_none() {
            let reason = match offset {
                Some(0x514 | 0x560..=0x570) if i == 3 => "SPIM3 hardware CSN, timing or DCX",
                Some(0x540 | 0x550) => "EasyDMA list",
                None | Some(0..=0x20) => "task, frequency or EasyDMA range",
                _ => "register or value",
            };
            self.failure = Some(format!(
                "unsupported {} mode {} {reason} at {:#010x}",
                name(c.base),
                m.mode,
                c.base + offset.unwrap_or(0)
            ))
        }
        for a in m.spi.components() {
            if let SpiComponent::St7789(d) = &a.model
                && let Some(err) = &d.unsupported
            {
                self.failure = Some(err.clone())
            }
        }
        if held != m.stretching() {
            self.resolve()
        }
        if changed {
            self.schedule_serial()
        }
        r
    }
    pub fn keep_components(&mut self, old: &mut Self) {
        self.serial_wires = std::mem::take(&mut old.serial_wires);
        self.wired = std::mem::take(&mut old.wired);
        self.i2s.audio = old.i2s.audio.take();
        self.refresh_audio();
        for (m, prev) in self.master.iter_mut().zip(old.master.iter_mut()) {
            m.spi = std::mem::take(&mut prev.spi);
            m.i2c = std::mem::take(&mut prev.i2c);
            m.links();
        }
    }
}

impl Bus {
    fn linked(&self, a: u32, b: u32) -> bool {
        a < 48
            && b < 48
            && (a == b
                || self.serial_wires.iter().any(|&[x, y]| {
                    (x as u32, y as u32) == (a, b) || (x as u32, y as u32) == (b, a)
                }))
    }
    pub(super) fn select_edges(&mut self, old: u64, new: u64) {
        for i in 0..3 {
            let port = &self.master[i];
            if port.mode != 2 || port.csn >= 48 {
                continue;
            }
            let bit = 1 << port.csn;
            if (old ^ new) & bit != 0 {
                if self.host.busy(i) {
                    self.failure = Some("simultaneous host and pin CSN".into());
                    return;
                }
                self.with_master(i, None, |m, c| m.select(new & bit == 0, c));
            }
        }
    }
    fn connected(&self, i: usize, j: usize) -> bool {
        let m = &self.master[i];
        let t = &self.master[j];
        match (m.mode, t.mode) {
            (7, 2) => t.selected() && self.linked(m.pins[0], t.pins[0]),
            (6, 9) => self.linked(m.pins[0], t.pins[0]) && self.linked(m.pins[1], t.pins[1]),
            _ => false,
        }
    }
    pub(super) fn sync_twi(&mut self, i: usize) {
        if self.master[i].mode != 6 {
            return;
        }
        let j = 1 - i;
        let wired = self.connected(i, j) && !self.host.busy(j);
        if wired && !self.master[i].selected() && self.master[j].selected() {
            self.with_master(j, None, |t, c| {
                t.end_command(c);
                Some(())
            });
        }
        let scl = self.master[i].pins[0];
        let low = self.drive & !self.level;
        let hold = wired && self.master[j].stretching() || scl < 48 && low & (1 << scl) != 0;
        let m = &mut self.master[i];
        m.stretch(self.now, hold);
        if self.serial_due[i + 2] != m.due {
            self.serial_due[i + 2] = m.due;
            self.schedule_serial();
        }
    }
    pub(super) fn advance_port(&mut self, i: usize) {
        let mut peers = (0..3).filter(|&j| self.connected(i, j));
        let Some(j) = peers.next() else {
            self.with_master(i, None, |m, c| m.advance(c, None));
            return;
        };
        if peers.next().is_some() {
            self.failure = Some(format!("multiple SPIS targets selected on SPIM{i}"));
            return;
        }
        if self.host.busy(j) {
            self.failure = Some("simultaneous serial masters".into());
            return;
        }
        let [a, b, c] = self.master[i].pins;
        // SPIS.PSEL puts MISO before MOSI, opposite to SPIM.PSEL.
        let [_, miso, mosi] = self.master[j].pins;
        let spi = self.master[i].mode == 7;
        let links = (self.linked(b, mosi), self.linked(c, miso));
        let [m, t] = self.master.get_disjoint_mut([i, j]).unwrap();
        let mut ctx = Context {
            base: MASTER[i],
            now: self.now,
            out: &mut self.events,
            discard: 0,
            failure: &mut self.failure,
            ram: self.power.dma(&mut self.ram),
            pads: self.pads,
        };
        let held = t.stretching();
        let peer = crate::ip::master::Peer {
            base: MASTER[j],
            port: t,
            links,
        };
        if m.advance(&mut ctx, Some(peer)).is_none() {
            self.failure = Some(format!(
                "unsupported serial transfer on {} PSEL {a}",
                name(MASTER[i])
            ));
        }
        self.serial_due[2 + i] = m.due;
        self.irq_dirty |= (4 << i) | (4 << j);
        if held != t.stretching() {
            self.resolve()
        }
        if !spi {
            self.sync_twi(i)
        }
        self.schedule_serial()
    }
}

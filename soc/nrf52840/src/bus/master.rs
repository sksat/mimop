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
            ram: &mut self.ram,
            out: &mut self.events,
            pads: self.pads,
        };
        let m = &mut self.master[i];
        let r = f(m, &mut c);
        self.serial_due[i + 2] = m.due;
        self.serial_next = self.serial_due.iter().flatten().copied().min();
        self.serial_dirty |= 4 << i;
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
        r
    }
    pub fn keep_components(&mut self, old: &mut Self) {
        self.wired = std::mem::take(&mut old.wired);
        for (m, prev) in self.master.iter_mut().zip(old.master.iter_mut()) {
            m.spi = std::mem::take(&mut prev.spi);
            m.i2c = std::mem::take(&mut prev.i2c);
            m.links();
        }
    }
}

//! Instance connections bypass the alternate-function mux. Only GPIO CS
//! observes pad levels. I2C wakeup from Stop is not modelled.
use super::*;
use crate::{
    i2c::{I2c, I2cDeviceModel, I2cPort},
    spi::{Spi, SpiDeviceModel, SpiPort},
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Links {
    pub(super) spi: [Spi; 3],
    pub(super) i2c: [I2c; 3],
    #[serde(skip)]
    deadline: Option<Tick>,
    #[serde(skip)]
    cs: essiun_st_ip::spi_cs::ChipSelects,
    spi_ports: [SpiPort; 3],
    i2c_ports: [I2cPort; 3],
    // The IP latches each phase deadline. Stop freezes HCLK even mid-phase.
    pub(super) stopped_ticks: u64,
}
impl Links {
    pub(super) fn new() -> Self {
        Self {
            spi: SpiId::ALL.map(Spi::new),
            i2c: Default::default(),
            deadline: None,
            cs: Default::default(),
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
            stopped_ticks: 0,
        }
    }
    pub(super) fn inherit_ports(&mut self, old: &mut Self) {
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.rebuild_cs();
    }
    fn refresh_deadline(&mut self) {
        self.deadline = self.earliest_phase();
    }
    fn earliest_phase(&self) -> Option<Tick> {
        self.spi
            .iter()
            .filter_map(Spi::next_event)
            .chain(self.i2c.iter().filter_map(I2c::next_event))
            .min()
    }
    pub(super) fn deadline(&self) -> Option<Tick> {
        self.deadline?.0.checked_add(self.stopped_ticks).map(Tick)
    }
    pub(super) fn rebuild_cs(&mut self) {
        self.cs.rebuild(&self.spi_ports);
    }
}
impl Stm32l476Bus {
    fn link_time(&self) -> Tick {
        Tick(self.now.0 - self.links.stopped_ticks)
    }
    pub(super) fn clocked(&self, (en, bit): (u32, u8)) -> bool {
        !self.power.stopped() && self.rcc.gate(en, bit)
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.links.spi_ports[id.index()]
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.links.i2c_ports[id.index()]
    }
    pub fn attach_spi_device(
        &mut self,
        id: SpiId,
        model: SpiDeviceModel,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        let key = cs.map(|(p, pin)| {
            assert!(pin < 16);
            (p.index() * 16 + pin) as u16
        });
        let i = self.links.spi_ports[id.index()].attach(model, key);
        self.links.rebuild_cs();
        if let Some((port, _)) = cs {
            let i = port.index();
            self.links
                .cs
                .publish(&mut self.links.spi_ports, i, self.gpio[i].pad_levels());
        }
        i
    }
    pub fn attach_i2c_device(&mut self, id: I2cId, model: I2cDeviceModel) -> usize {
        self.links.i2c_ports[id.index()].attach(model)
    }
    pub(super) fn refresh_cs(&mut self, levels: &[u16; 8]) {
        self.links
            .cs
            .sample(&mut self.links.spi_ports, |i| levels[i]);
    }
    fn sync_spi(&mut self, i: usize) {
        let now = self.link_time();
        self.links.spi[i].sync(now, &mut self.links.spi_ports[i]);
    }
    fn sync_i2c(&mut self, i: usize) {
        let now = self.link_time();
        self.links.i2c[i].sync(now, &mut self.links.i2c_ports[i]);
    }
    pub(super) fn sync_due_links(&mut self) {
        if self.links.deadline.is_none_or(|t| t > self.link_time()) {
            return;
        }
        let now = self.link_time();
        for i in 0..3 {
            if self.links.spi[i].next_event().is_some_and(|t| t <= now) {
                self.sync_spi(i);
            }
            if self.links.i2c[i].next_event().is_some_and(|t| t <= now) {
                self.sync_i2c(i);
            }
        }
        self.dirty.links = true;
        self.links.refresh_deadline();
    }
    pub(super) fn reset_links(&mut self, off: u32, reset: u32) {
        let held =
            |(en, bit): (u32, u8)| off + (AHB1ENR - AHB1RSTR) == en && reset & (1 << bit) != 0;
        for id in SpiId::ALL {
            if held(id.gate()) {
                self.links.spi[id.index()].reset();
            }
        }
        for id in I2cId::ALL {
            if held(id.gate()) {
                self.links.i2c[id.index()].reset();
            }
        }
    }
    pub(super) fn bind_links(&mut self) {
        self.dirty.links = true;
        let now = self.link_time();
        for id in SpiId::ALL {
            let enabled = self.clocked(id.gate());
            let spi = &mut self.links.spi[id.index()];
            spi.set_apb_divider(self.rcc.apb_divider(id.gate().0), now);
            spi.set_clock_enabled(enabled, now);
        }
        for id in I2cId::ALL {
            let kernel = self.rcc.i2c_kernel_hz(id);
            let enabled = self.clocked(id.gate()) && kernel != 0;
            let i2c = &mut self.links.i2c[id.index()];
            i2c.set_apb_divider(self.rcc.apb_divider(APB1ENR1), now);
            i2c.set_kernel_ratio(self.rcc.hclk_hz(), kernel);
            i2c.set_clock_enabled(enabled, now);
        }
        self.links.refresh_deadline();
    }
    pub(super) fn sample_links(&self, nvic: &mut Nvic) {
        for id in SpiId::ALL {
            nvic.set_line(
                id.irq(),
                self.clocked(id.gate()) && self.links.spi[id.index()].irq_line(),
            );
        }
        for id in I2cId::ALL {
            let i2c = &self.links.i2c[id.index()];
            let enabled = self.clocked(id.gate());
            nvic.set_line(id.ev_irq(), enabled && i2c.ev_irq_line());
            nvic.set_line(id.er_irq(), enabled && i2c.er_irq_line());
        }
    }
    pub(super) fn access_spi(
        &mut self,
        id: SpiId,
        off: u32,
        lanes: u32,
        value: Option<u32>,
    ) -> u32 {
        let now = self.link_time();
        self.sync_spi(id.index());
        self.dirty.links = true;
        self.deadline.set(None);
        let spi = &mut self.links.spi[id.index()];
        let result = if let Some(v) = value {
            spi.write(off, v, lanes, now);
            if let Some(reason) = spi.unsupported() {
                self.unsupported = Some(format!("unsupported STM32L476 {} {reason}", id.name()));
            }
            0
        } else {
            spi.read_lanes(off, lanes, now)
        };
        self.links.refresh_deadline();
        result
    }
    pub(super) fn access_i2c(
        &mut self,
        id: I2cId,
        off: u32,
        lanes: u32,
        value: Option<u32>,
    ) -> u32 {
        let now = self.link_time();
        self.sync_i2c(id.index());
        if value.is_some() || off == crate::i2c::reg::RXDR {
            self.dirty.links = true;
            self.deadline.set(None);
        }
        let i2c = &mut self.links.i2c[id.index()];
        let result = if let Some(v) = value {
            i2c.write(off, v, lanes, now);
            if let Some(reason) = i2c.unsupported() {
                self.unsupported = Some(format!("unsupported STM32L476 {} {reason}", id.name()));
            }
            0
        } else {
            i2c.read(off, now)
        };
        self.links.refresh_deadline();
        result
    }
    pub(super) fn validate_links(&self) -> Result<(), StateError> {
        for id in SpiId::ALL {
            let i = id.index();
            self.links.spi[i].validate_restored()?;
            self.links.i2c[i].validate_restored()?;
            self.links.spi_ports[i].validate_restored()?;
            self.links.i2c_ports[i].validate_restored()?;
            if self.links.spi[i].instance() != id
                || self.links.spi_ports[i]
                    .devices()
                    .iter()
                    .any(|d| match d.cs {
                        None => !d.selected,
                        Some(key) => {
                            key >= 128
                                || d.selected
                                    == (self.gpio[key as usize / 16].pad_levels()
                                        & (1 << (key % 16))
                                        != 0)
                        }
                    })
            {
                return Err(StateError::InvalidState("STM32L476 SPI attachment".into()));
            }
        }
        if self.links.stopped_ticks > self.now.0
            || self
                .links
                .earliest_phase()
                .and_then(|t| t.0.checked_add(self.links.stopped_ticks).map(Tick))
                .is_some_and(|t| t <= self.now)
        {
            return Err(StateError::InvalidState("STM32L476 SPI/I2C clock".into()));
        }
        Ok(())
    }
}

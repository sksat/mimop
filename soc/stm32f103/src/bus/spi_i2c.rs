//! Instance connections bypass AF routing. CS follows the pad level; a released CS is inactive.
use super::*;
use crate::{
    i2c::{self, I2c, I2cDeviceModel, I2cId, I2cPort},
    spi::{self, Spi, SpiDeviceModel, SpiId, SpiPort},
};
use essiun_core::state::{RestoreState, StateError};

#[derive(Clone, Copy)]
pub(super) enum Instance {
    Spi(SpiId),
    I2c(I2cId),
}

impl Instance {
    const ALL: [Self; 4] = [
        Self::Spi(SpiId::One),
        Self::Spi(SpiId::Two),
        Self::I2c(I2cId::One),
        Self::I2c(I2cId::Two),
    ];
    fn base(self) -> u32 {
        match self {
            Self::Spi(id) => id.base(),
            Self::I2c(id) => id.base(),
        }
    }
    pub(super) fn gate(self) -> PeripheralId {
        match self {
            Self::Spi(id) => id.peripheral_id(),
            Self::I2c(id) => id.peripheral_id(),
        }
    }
    pub(super) fn dr(self) -> u32 {
        match self {
            Self::Spi(_) => spi::reg::DR,
            Self::I2c(_) => i2c::reg::DR,
        }
    }
    fn channels(self) -> (usize, usize) {
        match self {
            Self::Spi(id) => id.dma_channels(),
            Self::I2c(id) => id.dma_channels(),
        }
    }
    pub(super) fn decode(address: u32) -> Option<Target> {
        Self::ALL.into_iter().find_map(|id| {
            let o = address.wrapping_sub(id.base());
            (o < 1024).then_some(Target::Serial(id, o))
        })
    }
    pub(super) fn valid_dma(ch: usize, par: u32, tx: bool) -> bool {
        Self::ALL.into_iter().any(|id| {
            let (rx_ch, tx_ch) = id.channels();
            par == id.base() + id.dr() && ch + 1 == if tx { tx_ch } else { rx_ch }
        })
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Devices {
    spi: [Spi; 2],
    i2c: [I2c; 2],
    #[serde(skip)]
    pub(super) deadline: Option<Tick>,
    #[serde(skip)]
    pub(super) irq_dirty: bool,
    #[serde(skip)]
    cs: essiun_st_ip::spi_cs::ChipSelects,
    spi_ports: [SpiPort; 2],
    i2c_ports: [I2cPort; 2],
}
impl Devices {
    pub(super) fn new() -> Self {
        Self {
            spi: SpiId::ALL.map(SpiId::controller),
            i2c: I2cId::ALL.map(I2cId::controller),
            deadline: None,
            irq_dirty: true,
            cs: Default::default(),
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
        }
    }
    pub(super) fn rebuild_caches(&mut self) {
        self.refresh_deadline();
        self.cs.rebuild(&self.spi_ports);
    }
    pub(super) fn validate(&self) -> Result<(), StateError> {
        if self.spi_ports.iter().flat_map(SpiPort::devices).any(|d| {
            d.cs.is_some_and(|k| usize::from(k / 16) >= PortId::ALL.len())
        }) {
            return Err(StateError::InvalidState("SPI CS pin".into()));
        }
        for s in &self.spi {
            s.validate_restored()?;
        }
        for i in &self.i2c {
            i.validate_restored()?;
        }
        for port in &self.spi_ports {
            port.validate_restored()?;
        }
        for port in &self.i2c_ports {
            port.validate_restored()?;
        }
        Ok(())
    }
    fn refresh_deadline(&mut self) {
        self.deadline = self
            .spi
            .iter()
            .filter_map(Spi::next_event)
            .chain(self.i2c.iter().filter_map(I2c::next_event))
            .min();
        self.irq_dirty = true;
    }
}

impl Stm32f103Bus {
    pub(super) fn sample_devices(&self, nvic: &mut crate::nvic::Nvic) {
        for id in SpiId::ALL {
            nvic.set_line(
                id.irq(),
                self.clocked(id.peripheral_id()) && self.devices.spi[id.index()].irq_line(),
            );
        }
        for id in I2cId::ALL {
            let i = &self.devices.i2c[id.index()];
            let enabled = self.clocked(id.peripheral_id());
            nvic.set_line(id.event_irq(), enabled && i.ev_irq_line());
            nvic.set_line(id.error_irq(), enabled && i.er_irq_line());
        }
    }
    pub(super) fn device_request(&self, ch: usize) -> bool {
        // RM0008 §13.3.7. CPAR selects the data endpoint independently of the wired OR.
        Instance::ALL.into_iter().any(|id| {
            let (rx, tx) = id.channels();
            if (ch + 1 != rx && ch + 1 != tx) || !self.clocked(id.gate()) {
                return false;
            }
            match id {
                Instance::Spi(id) => {
                    let s = &self.devices.spi[id.index()];
                    (ch + 1 == rx && s.rx_dma_request()) || (ch + 1 == tx && s.tx_dma_request())
                }
                Instance::I2c(id) => {
                    let i = &self.devices.i2c[id.index()];
                    (ch + 1 == rx && i.rx_dma_request()) || (ch + 1 == tx && i.tx_dma_request())
                }
            }
        })
    }
    /// Instance connection bypasses AF checks. Optional GPIO CS is active low.
    pub fn attach_spi_device(
        &mut self,
        id: SpiId,
        model: SpiDeviceModel,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        let key = cs.map(|(port, pin)| {
            assert!(pin < 16);
            (port.index() * 16 + pin) as u16
        });
        let n = self.devices.spi_ports[id.index()].attach(model, key);
        if let Some((port, _)) = cs {
            self.devices.cs.rebuild(&self.devices.spi_ports);
            self.refresh_cs(port.index());
        }
        n
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.devices.spi_ports[id.index()]
    }
    /// Instance connection bypasses SCL/SDA pad checks.
    pub fn attach_i2c_device(&mut self, id: I2cId, model: I2cDeviceModel) -> usize {
        self.devices.i2c_ports[id.index()].attach(model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.devices.i2c_ports[id.index()]
    }
    pub(super) fn inherit_devices(&mut self, old: &mut Self) {
        self.devices.spi_ports = std::mem::take(&mut old.devices.spi_ports);
        self.devices.i2c_ports = std::mem::take(&mut old.devices.i2c_ports);
        self.devices.cs.rebuild(&self.devices.spi_ports);
        for p in PortId::ALL {
            self.refresh_cs(p.index());
        }
    }
    pub(super) fn refresh_cs(&mut self, p: usize) {
        let mut pins = self.devices.cs.mask(p);
        if pins == 0 {
            return;
        }
        let gpio = &self.gpio[p];
        let mut levels = gpio.pad_levels();
        let drive = gpio.drive();
        let external = gpio.external_inputs();
        // A floating CS counts as released, like a board pull-up.
        while pins != 0 {
            let pin = pins.trailing_zeros() as usize;
            pins &= pins - 1;
            if drive[pin] == PinDrive::Undriven && external[pin].is_none() {
                levels |= 1 << pin;
            }
        }
        self.devices
            .cs
            .publish(&mut self.devices.spi_ports, p, levels);
    }
    fn sync_instance(&mut self, id: Instance) {
        self.events_dirty.set(true);
        match id {
            Instance::Spi(id) => {
                let n = id.index();
                self.devices.spi[n].sync(self.now, &mut self.devices.spi_ports[n]);
            }
            Instance::I2c(id) => {
                let n = id.index();
                if self.devices.i2c[n].dma_enabled() {
                    let count = self.i2c_dma_count(id);
                    self.devices.i2c[n].set_dma_remaining(count);
                }
                let i = &mut self.devices.i2c[n];
                i.sync(self.now, &mut self.devices.i2c_ports[n]);
            }
        }
    }
    pub(super) fn service_serial(&mut self) -> bool {
        if self.devices.deadline.is_none_or(|t| t > self.now) {
            return false;
        }
        for id in Instance::ALL {
            self.sync_instance(id);
        }
        self.devices.refresh_deadline();
        true
    }
    pub(super) fn refresh_serial(&mut self) {
        let clocks = self.rcc.clocks();
        for id in Instance::ALL {
            self.sync_instance(id);
            let reset = self.rcc.in_reset(id.gate());
            let enabled = self.clocked(id.gate());
            match id {
                Instance::Spi(id) => {
                    let s = &mut self.devices.spi[id.index()];
                    if reset {
                        s.reset();
                    }
                    s.set_apb_divider(id.divider(clocks), self.now);
                    s.set_clock_enabled(enabled, self.now);
                }
                Instance::I2c(id) => {
                    let i = &mut self.devices.i2c[id.index()];
                    if reset {
                        i.reset();
                    }
                    i.set_apb_divider(id.divider(clocks), self.now);
                    i.set_clock_enabled(enabled, self.now);
                }
            }
        }
        self.devices.refresh_deadline();
    }
    pub(super) fn read_serial(&mut self, id: Instance, o: u32, lanes: u32) -> u32 {
        self.sync_instance(id);
        let value = match id {
            Instance::Spi(id) => self.devices.spi[id.index()].read_lanes(o & !3, lanes, self.now),
            Instance::I2c(id) => self.devices.i2c[id.index()].read(o & !3, self.now),
        };
        self.devices.refresh_deadline();
        // Clearing ADDR via SR2 can assert TXE.
        if matches!(id, Instance::I2c(_)) && o & !3 == i2c::reg::SR2 {
            self.service_dma(false);
        }
        value
    }
    pub(super) fn write_serial(&mut self, id: Instance, o: u32, v: u32, lanes: u32) {
        self.sync_instance(id);
        let reason = match id {
            Instance::Spi(id) => {
                let s = &mut self.devices.spi[id.index()];
                s.write(o & !3, v, lanes, self.now);
                s.unsupported()
            }
            Instance::I2c(id) => {
                let i = &mut self.devices.i2c[id.index()];
                i.write(o & !3, v, lanes, self.now);
                i.unsupported()
            }
        };
        self.devices.refresh_deadline();
        if let Some(reason) = reason {
            self.unsupported = Some(format!("unsupported: {reason}"));
        }
    }
}

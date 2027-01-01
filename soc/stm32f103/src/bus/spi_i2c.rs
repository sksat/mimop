//! Instance connections bypass AF routing. CS follows the pad level; a released CS is inactive.
use super::*;
use crate::{
    gpio::{Pad, pad_key},
    i2c::{self, I2c, I2cComponent, I2cId, I2cPort, I2cRoute},
    spi::{self, Spi, SpiComponent, SpiId, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use mimop::components::bus_wiring::RouteError;
use mimop::state::{RestoreState, StateError};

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
    pub(super) events: Deadlines<4>,
    #[serde(skip)]
    pub(super) irq_dirty: u8,
    #[serde(skip)]
    has_routes: bool,
    #[serde(skip)]
    cs: mimop_stm32_common::ip::spi_cs::ChipSelects,
    i2c_wire: Option<Box<i2c_line::Wire>>,
    wire: Option<Box<mimop_stm32_common::ip::spi_cs::Wire>>,
    spi_ports: [SpiPort; 2],
    i2c_ports: [I2cPort; 2],
}
impl Devices {
    pub(super) fn new() -> Self {
        Self {
            spi: SpiId::ALL.map(SpiId::controller),
            i2c: I2cId::ALL.map(I2cId::controller),
            events: Default::default(),
            irq_dirty: 15,
            has_routes: false,
            cs: Default::default(),
            wire: None,
            i2c_wire: None,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
        }
    }
    pub(super) fn rebuild_caches(&mut self) {
        self.refresh_deadline();
        self.has_routes = self.i2c_wire.is_some()
            || self.wire.is_some()
            || self.spi_ports.iter().any(SpiPort::has_routes)
            || self.i2c_ports.iter().any(I2cPort::has_routes);
        self.cs.rebuild(&self.spi_ports);
    }
    pub(super) fn validate(&self) -> Result<(), StateError> {
        if self
            .spi_ports
            .iter()
            .flat_map(SpiPort::components)
            .any(|d| {
                d.cs.is_some_and(|k| usize::from(k / 16) >= PortId::ALL.len())
            })
        {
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
        for id in Instance::ALL {
            self.update(id);
        }
    }
    fn update(&mut self, id: Instance) {
        let (i, due) = match id {
            Instance::Spi(id) => (id.index(), self.spi[id.index()].next_event()),
            Instance::I2c(id) => (2 + id.index(), self.i2c[id.index()].next_event()),
        };
        self.events.update(i, due);
        self.irq_dirty |= 1 << i;
    }
}

impl Stm32f103Bus {
    pub(super) fn serial_dma_complete(&mut self, address: u32, tx: bool) {
        if let Some(id) = SpiId::ALL
            .into_iter()
            .find(|id| id.base() + spi::reg::DR == address)
        {
            self.devices.spi[id.index()].dma_complete(tx);
        } else if tx
            && let Some(id) = I2cId::ALL
                .into_iter()
                .find(|id| id.base() + i2c::reg::DR == address)
        {
            self.devices.i2c[id.index()].dma_tx_complete();
        }
    }
    pub fn set_i2c_smba(&mut self, id: I2cId, low: bool) {
        let i = id.index();
        self.devices.i2c[i].smba(low);
        self.devices.irq_dirty |= 1 << (2 + i);
        self.events_dirty.set(true);
    }
    pub fn i2c_smba_low(&self, id: I2cId) -> bool {
        self.devices.i2c[id.index()].drives_smba()
    }
    pub fn wire_i2c(
        &mut self,
        master: (u8, [u16; 2]),
        slave: (u8, [u16; 2]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.devices.i2c_wire = Some(i2c_line::Wire::new(master, slave, self.devices.i2c.len())?);
        self.devices.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.now;
        i2c_line::submit(&mut self.devices.i2c, x, now, hz)?;
        self.devices.refresh_deadline();
        self.events_dirty.set(true);
        Ok(())
    }
    pub fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        i2c_line::result(&mut self.devices.i2c)
    }
    pub fn wire_spi(
        &mut self,
        master: (u8, [u16; 3]),
        slave: (u8, [u16; 3]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.devices.wire = Some(mimop_stm32_common::ip::spi_cs::Wire::new(master, slave, 2)?);
        self.devices.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.now;
        mimop_stm32_common::ip::spi::External::submit(
            &mut self.devices.spi,
            self.devices.wire.as_deref(),
            x,
            now,
            hz,
            |spi| (spi.bits(), &mut spi.external),
        )?;
        self.devices.refresh_deadline();
        self.events_dirty.set(true);
        Ok(())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        mimop_stm32_common::ip::spi::External::take_next(
            self.devices.spi.iter_mut().map(|spi| &mut spi.external),
        )
    }

    pub(super) fn sample_devices(&mut self, nvic: &mut crate::nvic::Nvic) {
        let dirty = std::mem::take(&mut self.devices.irq_dirty);
        for i in mimop_stm32_common::boundary::indices(dirty.into()) {
            let id = Instance::ALL[i];
            let enabled = self.clocked(id.gate());
            match id {
                Instance::Spi(id) => {
                    nvic.set_line(id.irq(), enabled && self.devices.spi[id.index()].irq_line())
                }
                Instance::I2c(id) => {
                    let ip = &self.devices.i2c[id.index()];
                    nvic.set_line(id.event_irq(), enabled && ip.ev_irq_line());
                    nvic.set_line(id.error_irq(), enabled && ip.er_irq_line());
                }
            }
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
    pub fn attach_spi_component(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        self.attach_spi(id, model, cs, None)
    }
    pub fn attach_spi_component_routed(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<Pad>,
        (sck, mosi, miso): SpiPads,
    ) -> usize {
        let route = SpiRoute {
            sck: pad_key(sck),
            mosi: mosi.map(pad_key),
            miso: miso.map(pad_key),
        };
        self.attach_spi(id, model, cs, Some(route))
    }

    fn attach_spi(
        &mut self,
        id: SpiId,
        model: SpiComponent,
        cs: Option<Pad>,
        route: Option<SpiRoute>,
    ) -> usize {
        let key = cs.map(pad_key);
        let port = &mut self.devices.spi_ports[id.index()];
        let i = if let Some(r) = route {
            port.attach_routed(model, key, r)
        } else {
            port.attach(model, key)
        };
        self.devices.has_routes |= route.is_some();
        if let Some((port, _)) = cs {
            self.devices.cs.rebuild(&self.devices.spi_ports);
            self.refresh_cs(port.index());
        }
        if route.is_some() {
            self.refresh_links();
        }
        i
    }
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.devices.i2c_ports[id.index()].attach(model)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: I2cId,
        model: I2cComponent,
        (scl, sda): (Pad, Pad),
    ) -> usize {
        let n = self.devices.i2c_ports[id.index()].attach_routed(
            model,
            I2cRoute {
                scl: pad_key(scl),
                sda: pad_key(sda),
            },
        );
        self.devices.has_routes = true;
        self.refresh_links();
        n
    }

    pub(super) fn reroute_ports(&mut self) {
        if !self.devices.has_routes {
            return;
        }
        // A frame ending on this tick still sees the preceding mux configuration.
        for id in Instance::ALL {
            let routed = match id {
                Instance::Spi(id) => self.spi_port(id).has_routes(),
                Instance::I2c(id) => self.i2c_port(id).has_routes(),
            };
            if routed {
                self.sync_instance(id);
            }
        }
        self.devices.refresh_deadline();
        self.refresh_links();
    }

    fn bus_route(
        ports: &[GpioPort],
        afio: &crate::afio::Afio,
        key: u16,
        signal: mimop::bus_component::BusSignal,
        id: u8,
    ) -> Result<(), RouteError> {
        let (index, pin) = (usize::from(key) / 16, usize::from(key) % 16);
        let gpio = ports.get(index).ok_or(RouteError::Invalid)?;
        let port = PortId::ALL[index];
        crate::af::bus_linked(afio, port, pin, gpio.pin_mode(pin), signal, id, false)
    }
    pub fn bus_route_error(
        &self,
        key: u16,
        signal: mimop::bus_component::BusSignal,
        id: u8,
    ) -> Option<String> {
        Self::bus_route(&self.gpio, &self.afio, key, signal, id)
            .err()
            .map(RouteError::explain)
    }
    pub(super) fn refresh_links(&mut self) {
        for i in 0..2 {
            if self.devices.spi[i].master_enabled() {
                self.bind_master(i);
            }
        }
        if !self.devices.has_routes {
            return;
        }
        use mimop::bus_component::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, &self.afio, key, signal, id as u8 + 1).is_ok()
        };
        if let Some(w) = &mut self.devices.i2c_wire {
            w.refresh(linked)
        }
        if let Some(wire) = &mut self.devices.wire {
            let slave = wire.slave_bus();
            wire.refresh(|i, key, signal| {
                if i + 1 != slave as usize {
                    return linked(i, key, signal);
                }
                let index = usize::from(key / 16);
                let pin = usize::from(key % 16);
                self.gpio.get(index).is_some_and(|port| {
                    crate::af::bus_linked(
                        &self.afio,
                        PortId::ALL[index],
                        pin,
                        port.pin_mode(pin),
                        signal,
                        slave,
                        true,
                    )
                    .is_ok()
                })
            });
        }
        for (i, port) in self.devices.spi_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| SpiLinks {
                    sck: linked(i, r.sck, Sck),
                    mosi: r.mosi.is_some_and(|k| linked(i, k, Mosi)),
                    miso: r.miso.is_some_and(|k| linked(i, k, Miso)),
                });
            }
        }
        for (i, port) in self.devices.i2c_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| linked(i, r.scl, Scl) && linked(i, r.sda, Sda));
            }
        }
    }

    fn bind_master(&mut self, i: usize) {
        use crate::gpio::PinMode;
        let keys = if i == 1 {
            [28, 29, 31, 30]
        } else if self.afio.read(crate::afio::reg::MAPR) & 1 != 0 {
            [15, 19, 21, 20]
        } else {
            [4, 5, 7, 6]
        };
        let pins = keys.map(|k: usize| {
            let p = k / 16;
            let n = k % 16;
            let mapped = match self.gpio[p].pin_mode(n) {
                PinMode::OutputAf { .. } => true,
                PinMode::InputFloating | PinMode::InputPull { .. } => k != keys[1],
                _ => false,
            };
            (mapped && self.afio.debug_drive(PortId::ALL[p], n).is_none()).then_some(k as u8)
        });
        self.devices.spi[i].bind_master(
            pins,
            self.devices.wire.as_ref().is_some_and(|w| w.observes(i)),
            |k| self.gpio[usize::from(k / 16)].external_inputs()[usize::from(k % 16)],
        );
    }
    fn publish_master(&mut self, i: usize) {
        self.devices.spi[i].publish_master(|k, v| {
            self.gpio[usize::from(k / 16)].set_af_output(usize::from(k % 16), v)
        });
    }
    pub(super) fn spi_external(&mut self, key: usize) {
        use crate::gpio::PinMode;
        let remap = self.afio.read(crate::afio::reg::MAPR) & 1 != 0;
        for (id, [nss, ck, di, dout]) in [
            (
                SpiId::One,
                if remap {
                    [15, 19, 21, 20]
                } else {
                    [4, 5, 7, 6]
                },
            ),
            (SpiId::Two, [28, 29, 31, 30]),
        ] {
            if (key == di || key == dout || key == ck)
                && self.devices.spi[id.index()].begin_pad_observation(self.now)
            {
                self.bind_master(id.index());
                self.publish_master(id.index());
                self.devices.update(Instance::Spi(id));
                self.events_dirty.set(true);
            }
            if key == di || key == dout {
                self.devices.spi[id.index()].master_input(
                    key as u8,
                    self.gpio[key / 16].pad_levels() & (1 << (key % 16)) != 0,
                );
            }
            if key != nss && key != ck {
                continue;
            }
            let level = |p: usize| {
                let port = &self.gpio[p / 16];
                let pin = p % 16;
                (matches!(
                    port.pin_mode(pin),
                    PinMode::InputFloating | PinMode::InputPull { .. }
                ) && self.afio.debug_drive(PortId::ALL[p / 16], pin).is_none())
                .then(|| port.pad_levels() & (1 << pin) != 0)
            };
            let Some(clock) = level(ck) else { continue };
            let output = self.devices.spi[id.index()].slave_pads(
                level(nss).unwrap_or(true),
                clock,
                level(di).unwrap_or(false),
            );
            if matches!(
                self.gpio[dout / 16].pin_mode(dout % 16),
                PinMode::OutputAf { .. }
            ) {
                self.gpio[dout / 16].set_af_output(dout % 16, output);
            }
            self.devices.update(Instance::Spi(id));
            self.service_dma(false);
        }
    }
    /// Observe the active master transfer without driving MISO.
    pub fn observe_spi_transfer(&mut self, id: SpiId) -> Option<Tick> {
        let i = id.index();
        let now = self.now;
        if !self.devices.spi[i].master_enabled()
            || self.devices.wire.as_ref().is_some_and(|w| w.observes(i))
        {
            return self.devices.spi[i].next_event();
        }
        self.devices.spi[i].observe_frame();
        self.bind_master(i);
        self.devices.spi[i].sync(now, &mut self.devices.spi_ports[i]);
        self.publish_master(i);
        let due = self.devices.spi[i].next_event();
        self.devices.update(Instance::Spi(id));
        self.events_dirty.set(true);
        due
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.devices.spi_ports[id.index()]
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.devices.i2c_ports[id.index()]
    }
    pub(super) fn inherit_devices(&mut self, old: &mut Self) {
        self.devices.wire = old.devices.wire.take();
        self.devices.i2c_wire = old.devices.i2c_wire.take();
        self.devices.spi_ports = std::mem::take(&mut old.devices.spi_ports);
        self.devices.i2c_ports = std::mem::take(&mut old.devices.i2c_ports);
        self.devices.rebuild_caches();
        self.reroute_ports();
        for p in PortId::ALL {
            self.refresh_cs(p.index());
        }
    }
    pub(super) fn refresh_cs(&mut self, p: usize) {
        if self.devices.cs.mask(p) == 0 {
            return;
        }
        let levels = self.gpio[p].cs_levels();
        self.devices
            .cs
            .publish(&mut self.devices.spi_ports, p, levels);
    }
    fn sync_instance(&mut self, id: Instance) {
        self.events_dirty.set(true);
        match id {
            Instance::Spi(id) => {
                let n = id.index();
                if let Some((master, slave, j)) = self
                    .devices
                    .wire
                    .as_ref()
                    .and_then(|w| w.pair(&mut self.devices.spi, n))
                {
                    master.sync_wired(self.now, slave);
                    self.devices.irq_dirty |= 1 << j;
                } else {
                    self.devices.spi[n].sync(self.now, &mut self.devices.spi_ports[n]);
                }
                self.publish_master(n);
            }
            Instance::I2c(id) => {
                let n = id.index();
                if self.devices.i2c[n].dma_enabled() {
                    let count = self.i2c_dma_count(id);
                    self.devices.i2c[n].set_dma_remaining(count);
                }
                if let Some(k) = i2c_line::sync(
                    &mut self.devices.i2c,
                    n,
                    self.now,
                    &mut self.devices.i2c_ports,
                    self.devices.i2c_wire.as_deref(),
                ) {
                    self.devices.irq_dirty |= 1 << (2 + k);
                    self.devices
                        .events
                        .update(2 + k, self.devices.i2c[k].next_event());
                }
            }
        }
    }
    pub(super) fn service_serial(&mut self) -> bool {
        if self.devices.events.next().is_none_or(|t| t > self.now) {
            return false;
        }
        for (i, id) in Instance::ALL.into_iter().enumerate() {
            if self.devices.events.at(i).is_some_and(|t| t <= self.now) {
                self.sync_instance(id);
                self.devices.update(id);
            } else if let Instance::I2c(port) = id
                && self.devices.i2c[port.index()].dma_enabled()
            {
                // The receive count is saved even between wire phases.
                let count = self.i2c_dma_count(port);
                self.devices.i2c[port.index()].set_dma_remaining(count);
            }
        }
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
        self.devices.update(id);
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
                if self
                    .devices
                    .wire
                    .as_ref()
                    .is_some_and(|w| w.observes(id.index()))
                {
                    s.observe_frame();
                }
                if matches!(o & !3, 0 | 4) {
                    self.bind_master(id.index());
                }
                self.publish_master(id.index());
                self.devices.spi[id.index()].unsupported()
            }
            Instance::I2c(id) => {
                let i = &mut self.devices.i2c[id.index()];
                i.write(o & !3, v, lanes, self.now);
                i.unsupported()
            }
        };
        self.devices.update(id);
        if let Some(reason) = reason {
            self.attention
                .set_unsupported(format!("unsupported: {reason}"));
        }
    }
}

use mimop_stm32_common::ip::i2c_line;

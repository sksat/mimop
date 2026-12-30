//! Instance connections bypass AF routing. Both modes use active-low GPIO CS.
use super::*;
use crate::{
    dma_map::SerialRequest,
    gpio::{Pad, pad_key},
    i2c::{I2c, I2cComponent, I2cId, I2cPort, I2cRoute},
    spi::{Spi, SpiComponent, SpiId, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use mimop_components::bus_wiring::RouteError;
use mimop_core::state::{RestoreState, StateError};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SerialPorts {
    pub(super) spi: [Spi; 5],
    pub(super) i2c: [I2c; 3],
    #[serde(skip)]
    pub(super) deadline: Option<Tick>,
    #[serde(skip)]
    dma_enabled: bool,
    #[serde(skip)]
    has_routes: bool,
    spi_ports: [SpiPort; 5],
    i2c_ports: [I2cPort; 3],
    #[serde(skip)]
    pub(super) cs: [u16; 6],
}

impl SerialPorts {
    pub(super) fn new<C: F4Chip>() -> Self {
        Self {
            spi: SpiId::ALL.map(|id| Spi::with_instance(C::spi_capabilities(id))),
            i2c: I2cId::ALL.map(|_| I2c::new(true)),
            deadline: None,
            dma_enabled: false,
            has_routes: false,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
            cs: [0; 6],
        }
    }
    pub(super) fn valid_instances<C: F4Chip>(&self) -> bool {
        SpiId::ALL
            .into_iter()
            .all(|id| C::SPI.contains(&id) || self.spi_ports[id.index()].is_empty())
    }
    pub(super) fn inherit(&mut self, old: &mut Self) {
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.cs = old.cs;
        self.has_routes = old.has_routes;
    }
    fn refresh_deadline(&mut self) {
        self.deadline = self
            .spi
            .iter()
            .filter_map(Spi::next_event)
            .chain(self.i2c.iter().filter_map(I2c::next_event))
            .min();
        self.dma_enabled = self.i2c.iter().any(I2c::dma_enabled);
    }
    pub(super) fn sync(&mut self, now: Tick) -> bool {
        if self.deadline.is_none_or(|d| d > now) {
            return false;
        }
        for (spi, port) in self.spi.iter_mut().zip(&mut self.spi_ports) {
            spi.sync(now, port);
        }
        for (i2c, port) in self.i2c.iter_mut().zip(&mut self.i2c_ports) {
            i2c.sync(now, port);
        }
        self.refresh_deadline();
        true
    }
    pub(super) fn update_cs(&mut self, index: usize, changed: u16, levels: u16) {
        let mut pins = changed & self.cs[index];
        while pins != 0 {
            let pin = pins.trailing_zeros();
            pins &= pins - 1;
            let key = index as u16 * 16 + pin as u16;
            for port in &mut self.spi_ports {
                port.set_cs_level(key, levels & (1 << pin) != 0);
            }
        }
    }
}
impl RestoreState for SerialPorts {
    fn validate_restored(&self) -> Result<(), StateError> {
        for spi in &self.spi {
            spi.validate_restored()?;
        }
        let invalid = |key: u16| usize::from(key) / 16 >= self.cs.len();
        for p in &self.spi_ports {
            p.validate_restored()?;
            if p.components().iter().filter_map(|d| d.route).any(|r| {
                invalid(r.sck) || r.mosi.is_some_and(invalid) || r.miso.is_some_and(invalid)
            }) {
                return Err(StateError::InvalidState("SPI route".into()));
            }
            if p.components().iter().any(|d| d.cs.is_some_and(invalid)) {
                return Err(StateError::InvalidState("SPI CS pin".into()));
            }
        }
        for i in &self.i2c {
            i.validate_restored()?;
        }
        for p in &self.i2c_ports {
            p.validate_restored()?;
            if p.routes()
                .iter()
                .filter_map(|d| d.route)
                .any(|r| invalid(r.scl) || invalid(r.sda))
            {
                return Err(StateError::InvalidState("I2C route".into()));
            }
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        self.has_routes = self.spi_ports.iter().any(SpiPort::has_routes)
            || self.i2c_ports.iter().any(I2cPort::has_routes);
        self.cs.fill(0);
        for p in &self.spi_ports {
            for key in p.components().iter().filter_map(|d| d.cs) {
                self.cs[usize::from(key) / 16] |= 1 << (key % 16);
            }
        }
        for spi in &mut self.spi {
            spi.rebuild_caches();
        }
        for i in &mut self.i2c {
            i.rebuild_caches();
        }
        for p in &mut self.i2c_ports {
            p.rebuild_caches();
        }
        self.refresh_deadline();
    }
}
impl<C: F4Chip> Stm32f4Bus<C> {
    /// Instance connection without AF checks. None means permanently selected.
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
        assert!(C::SPI.contains(&id));
        let key = cs.map(pad_key);
        if let Some((p, pin)) = cs {
            self.ports.cs[p.index()] |= 1 << pin;
        }
        let port = &mut self.ports.spi_ports[id.index()];
        let n = if let Some(route) = route {
            port.attach_routed(model, key, route)
        } else {
            port.attach(model, key)
        };
        if let Some(k) = key {
            port.set_cs_level(
                k,
                self.gpio[usize::from(k) / 16].cs_levels() & (1 << (k % 16)) != 0,
            );
        }
        if route.is_some() {
            self.ports.has_routes = true;
            self.refresh_links();
        }
        n
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        assert!(C::SPI.contains(&id));
        &self.ports.spi_ports[id.index()]
    }
    /// Instance connection without AF checks.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.ports.i2c_ports[id.index()].attach(model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.ports.i2c_ports[id.index()]
    }

    pub fn attach_i2c_component_routed(
        &mut self,
        id: I2cId,
        model: I2cComponent,
        (scl, sda): (Pad, Pad),
    ) -> usize {
        let n = self.ports.i2c_ports[id.index()].attach_routed(
            model,
            I2cRoute {
                scl: pad_key(scl),
                sda: pad_key(sda),
            },
        );
        self.ports.has_routes = true;
        self.refresh_links();
        n
    }

    pub(super) fn reroute_ports(&mut self) {
        if !self.ports.has_routes {
            return;
        }
        // A frame ending on this tick still sees the preceding mux configuration.
        let ports = &mut self.ports;
        for (ip, port) in ports.spi.iter_mut().zip(&mut ports.spi_ports) {
            if port.has_routes() {
                ip.sync(self.now, port);
            }
        }
        for (ip, port) in ports.i2c.iter_mut().zip(&mut ports.i2c_ports) {
            if port.has_routes() {
                ip.sync(self.now, port);
            }
        }
        ports.refresh_deadline();
        self.invalidate_serial_deadline();
        self.refresh_links();
    }

    fn bus_route(
        ports: &[GpioPort],
        key: u16,
        signal: mimop_core::bus_component::BusSignal,
        id: u8,
    ) -> Result<(), RouteError> {
        let (index, pin) = (usize::from(key) / 16, usize::from(key) % 16);
        let gpio = ports.get(index).ok_or(RouteError::Invalid)?;
        let port = PortId::ALL[index];
        use crate::gpio::reg::{AFRH, AFRL, MODER};
        RouteError::check_af(
            gpio.config(MODER),
            gpio.config(if pin < 8 { AFRL } else { AFRH }),
            pin,
            C::bus_af(port, pin, signal, id),
        )
    }
    pub fn bus_route_error(
        &self,
        key: u16,
        signal: mimop_core::bus_component::BusSignal,
        id: u8,
    ) -> Option<String> {
        Self::bus_route(&self.gpio, key, signal, id)
            .err()
            .map(RouteError::explain)
    }
    pub(super) fn refresh_links(&mut self) {
        if !self.ports.has_routes {
            return;
        }
        use crate::af::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, key, signal, id as u8 + 1).is_ok()
        };
        for (i, port) in self.ports.spi_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| SpiLinks {
                    sck: linked(i, r.sck, Sck),
                    mosi: r.mosi.is_some_and(|k| linked(i, k, Mosi)),
                    miso: r.miso.is_some_and(|k| linked(i, k, Miso)),
                });
            }
        }
        for (i, port) in self.ports.i2c_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| linked(i, r.scl, Scl) && linked(i, r.sda, Sda));
            }
        }
    }

    pub(super) fn decode_ports(address: u32) -> Option<Target> {
        let base = address & !0x3ff;
        let off = address & 0x3ff;
        C::SPI
            .iter()
            .find(|id| id.base() == base)
            .map(|id| Target::Spi(id.index(), off))
            .or_else(|| {
                I2cId::ALL
                    .into_iter()
                    .find(|id| id.base() == base)
                    .map(|id| Target::I2c(id.index(), off))
            })
    }
    pub(super) fn refresh_ports(&mut self) {
        let clocks = self.rcc.clocks();
        for &id in C::SPI {
            let enabled = self.enabled(Target::Spi(id.index(), 0));
            let spi = &mut self.ports.spi[id.index()];
            spi.set_apb_divider(
                if id.apb2() {
                    clocks.apb2_div
                } else {
                    clocks.apb1_div
                },
                self.now,
            );
            spi.set_clock_enabled(enabled, self.now);
        }
        for id in I2cId::ALL {
            let enabled = self.enabled(Target::I2c(id.index(), 0));
            let i = &mut self.ports.i2c[id.index()];
            i.set_apb_divider(clocks.apb1_div, self.now);
            i.set_clock_enabled(enabled, self.now);
        }
        self.ports.refresh_deadline();
    }
    pub(crate) fn port_irqs(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        C::SPI
            .iter()
            .map(|id| {
                let idx = id.index();
                let enabled = self.enabled(Target::Spi(idx, 0));
                (id.irq(), enabled && self.ports.spi[idx].irq_line())
            })
            .chain(I2cId::ALL.into_iter().flat_map(|id| {
                let idx = id.index();
                let enabled = self.enabled(Target::I2c(idx, 0));
                let i = &self.ports.i2c[idx];
                [
                    (id.ev_irq(), enabled && i.ev_irq_line()),
                    (id.er_irq(), enabled && i.er_irq_line()),
                ]
            }))
    }
    pub(super) fn port_access(&mut self, target: Target, lanes: u32, write: Option<u32>) -> u32 {
        let now = self.now;
        let (result, unsupported) = match target {
            Target::Spi(i, o) => {
                let spi = &mut self.ports.spi[i];
                spi.sync(now, &mut self.ports.spi_ports[i]);
                let offset = o & !3;
                let value = if let Some(v) = write {
                    spi.write(offset, v, lanes, now);
                    0
                } else if offset == crate::spi::reg::SR
                    && let Some(sr) = spi.poll_status()
                {
                    return sr;
                } else {
                    spi.read_lanes(offset, lanes, now)
                };
                (value, spi.unsupported())
            }
            Target::I2c(i, o) => {
                let ip = &mut self.ports.i2c[i];
                ip.sync(now, &mut self.ports.i2c_ports[i]);
                let value = if let Some(v) = write {
                    ip.write(o & !3, v, lanes, now);
                    0
                } else {
                    ip.read(o & !3, now)
                };
                (value, ip.unsupported())
            }
            _ => unreachable!(),
        };
        if let Some(reason) = unsupported {
            self.attention
                .set_unsupported(format!("unsupported: {reason}"));
        }
        self.ports.refresh_deadline();
        self.irq_sample_mask &= !IRQ_PORTS_HELD;
        self.irq_sample_mask |= IRQ_PORTS;
        self.invalidate_serial_deadline();
        self.service_dma();
        result
    }

    pub(super) fn port_request(&self, request: SerialRequest, dir: u32) -> bool {
        match request {
            SerialRequest::Spi(id) => {
                let ip = &self.ports.spi[id.index()];
                self.enabled(Target::Spi(id.index(), 0))
                    && if dir == 0 {
                        ip.rx_dma_request()
                    } else {
                        ip.tx_dma_request()
                    }
            }
            SerialRequest::I2c(id) => {
                let ip = &self.ports.i2c[id.index()];
                self.enabled(Target::I2c(id.index(), 0))
                    && if dir == 0 {
                        ip.rx_dma_request()
                    } else {
                        ip.tx_dma_request()
                    }
            }
        }
    }
    // LAST affects the ACK at byte completion, before the DMA reads DR.
    pub(super) fn refresh_i2c_dma(&mut self) {
        if !self.ports.dma_enabled {
            return;
        }
        let mut remaining = [0; 3];
        for (stream, s) in self.dma[0].streams.iter().enumerate() {
            if s.enabled()
                && s.direction() == 0
                && let Some(SerialRequest::I2c(id)) =
                    C::dma_request_spi_i2c(0, stream, s.channel(), 0)
            {
                remaining[id.index()] = s.ndtr;
            }
        }
        for (ip, n) in self.ports.i2c.iter_mut().zip(remaining) {
            ip.set_dma_remaining(n);
        }
    }
}

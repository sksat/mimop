//! I2C wakeup from Stop is not modelled.
use super::*;
use crate::{
    gpio::{Pad, pad_key},
    i2c::{I2c, I2cComponent, I2cPort, I2cRoute},
    spi::{Spi, SpiComponent, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use mimop::components::bus_wiring::RouteError;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Links {
    pub(super) sai: Option<Box<mimop_stm32_common::ip::sai::Fabric>>,
    pub(super) spi: [Spi; 3],
    pub(super) i2c: [I2c; 3],
    #[serde(skip)]
    pub(super) events: Deadlines<7>,
    #[serde(skip)]
    has_routes: bool,
    #[serde(skip)]
    cs: mimop_stm32_common::ip::spi_cs::ChipSelects,
    i2c_wire: Option<Box<i2c_line::Wire>>,
    wire: Option<Box<mimop_stm32_common::ip::spi_cs::Wire>>,
    spi_ports: [SpiPort; 3],
    i2c_ports: [I2cPort; 3],
    // The IP latches each phase deadline. Stop freezes HCLK even mid-phase.
    pub(super) stopped_ticks: u64,
}
impl Links {
    pub(super) fn new() -> Self {
        Self {
            sai: None,
            spi: SpiId::ALL.map(Spi::new),
            i2c: Default::default(),
            events: Default::default(),
            cs: Default::default(),
            has_routes: false,
            wire: None,
            i2c_wire: None,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
            stopped_ticks: 0,
        }
    }
    pub(super) fn inherit_ports(&mut self, old: &mut Self) {
        self.sai = old.sai.take();
        if let Some(s) = &mut self.sai {
            s.reset_all();
        }
        self.wire = old.wire.take();
        self.i2c_wire = old.i2c_wire.take();
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.rebuild_port_caches();
    }
    fn refresh_deadline(&mut self) {
        self.events.invalidate_all();
        self.events.refresh(|i| {
            if i == 6 {
                self.sai.as_ref().and_then(|a| a.next_event())
            } else if i < 3 {
                self.spi[i].next_event()
            } else {
                self.i2c[i - 3].next_event()
            }
        });
    }
    fn earliest_phase(&self) -> Option<Tick> {
        self.spi
            .iter()
            .filter_map(Spi::next_event)
            .chain(self.i2c.iter().filter_map(I2c::next_event))
            .chain(self.sai.as_ref().and_then(|a| a.next_event()))
            .min()
    }
    pub(super) fn deadline(&self) -> Option<Tick> {
        self.events
            .next()?
            .0
            .checked_add(self.stopped_ticks)
            .map(Tick)
    }
    pub(super) fn rebuild_port_caches(&mut self) {
        self.has_routes = self.i2c_wire.is_some()
            || self.wire.is_some()
            || self.spi_ports.iter().any(SpiPort::has_routes)
            || self.i2c_ports.iter().any(I2cPort::has_routes);
        self.cs.rebuild(&self.spi_ports);
    }
}
impl Stm32l476Bus {
    pub fn set_i2c_smba(&mut self, id: I2cId, low: bool) {
        let i = id.index();
        self.links.i2c[i].smba(low);
        self.dirty.links |= 1 << (3 + i);
        self.deadline.set(None);
    }
    pub fn i2c_smba_low(&self, id: I2cId) -> bool {
        self.links.i2c[id.index()].drives_smba()
    }
    pub fn wire_i2c(
        &mut self,
        master: (u8, [u16; 2]),
        slave: (u8, [u16; 2]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.links.i2c_wire = Some(i2c_line::Wire::new(master, slave, self.links.i2c.len())?);
        self.links.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.link_time();
        i2c_line::submit(&mut self.links.i2c, x, now, hz)?;
        self.links.refresh_deadline();
        self.deadline.set(None);
        Ok(())
    }
    pub fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        i2c_line::result(&mut self.links.i2c)
    }
    pub fn wire_spi(
        &mut self,
        master: (u8, [u16; 3]),
        slave: (u8, [u16; 3]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.links.wire = Some(mimop_stm32_common::ip::spi_cs::Wire::new(master, slave, 3)?);
        self.links.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.link_time();
        mimop_stm32_common::ip::spi::External::submit(
            &mut self.links.spi,
            self.links.wire.as_deref(),
            x,
            now,
            hz,
            |spi| (spi.bits(), &mut spi.external),
        )?;
        self.links.refresh_deadline();
        self.deadline.set(None);
        Ok(())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        mimop_stm32_common::ip::spi::External::take_next(
            self.links.spi.iter_mut().map(|spi| &mut spi.external),
        )
    }

    fn link_time(&self) -> Tick {
        Tick(self.now.0 - self.links.stopped_ticks)
    }
    pub(super) fn clocked(&self, (en, bit): (u32, u8)) -> bool {
        !self.power.stopped() && self.rcc.gate(en, bit)
    }
    pub(super) fn spi_external(&mut self, key: usize) {
        let t = self.link_time();
        if let Some(s) = &mut self.links.sai
            && (s.external(key, &mut self.gpio, t)
                || ["SAI1_EXTCLK", "SAI2_EXTCLK"]
                    .into_iter()
                    .enumerate()
                    .any(|(i, signal)| {
                        mimop_stm32_common::pin_functions::clock_input(
                            crate::pin_functions::SIGNALS,
                            &self.gpio,
                            key,
                            signal,
                        ) && s.kernel_cycle(i, &mut self.gpio, t)
                    }))
        {
            self.dirty.links();
            self.deadline.set(None);
            self.service_dma();
        }
        if let Some(i) = mimop_stm32_common::ip::spi::sample_external(
            &mut self.links.spi,
            &mut self.gpio,
            crate::pin_functions::SIGNALS,
            key,
            t,
        ) {
            self.links.events.update(i, self.links.spi[i].next_event());
            self.dirty.links();
            self.deadline.set(None);
            self.service_dma();
        }
    }
    /// Observe the active master transfer without driving MISO.
    pub fn observe_spi_transfer(&mut self, id: SpiId) -> Option<Tick> {
        let i = id.index();
        let now = self.link_time();
        if !self.links.spi[i].master_enabled()
            || self.links.wire.as_ref().is_some_and(|w| w.observes(i))
        {
            return self.links.spi[i].next_event();
        }
        self.links.spi[i].observe_frame();
        self.links.spi[i].route_spi(i, &mut self.gpio, crate::pin_functions::SIGNALS, false);
        self.links.spi[i].sync(now, &mut self.links.spi_ports[i]);
        self.links.spi[i].drive_spi(&mut self.gpio);
        let due = self.links.spi[i].next_event();
        self.links.events.update(i, due);
        self.dirty.links();
        self.deadline.set(None);
        due
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.links.spi_ports[id.index()]
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.links.i2c_ports[id.index()]
    }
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
        let port = &mut self.links.spi_ports[id.index()];
        let i = if let Some(r) = route {
            port.attach_routed(model, key, r)
        } else {
            port.attach(model, key)
        };
        self.links.rebuild_port_caches();
        if let Some((port, _)) = cs {
            let i = port.index();
            self.links
                .cs
                .publish(&mut self.links.spi_ports, i, self.gpio[i].cs_levels());
        }

        if route.is_some() {
            self.refresh_links();
        }
        i
    }
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.links.i2c_ports[id.index()].attach(model)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: I2cId,
        model: I2cComponent,
        (scl, sda): (Pad, Pad),
    ) -> usize {
        let n = self.links.i2c_ports[id.index()].attach_routed(
            model,
            I2cRoute {
                scl: pad_key(scl),
                sda: pad_key(sda),
            },
        );
        self.links.has_routes = true;
        self.refresh_links();
        n
    }

    pub(super) fn reroute_ports(&mut self) {
        let now = self.link_time();
        if let Some(a) = &mut self.links.sai {
            a.reroute(&mut self.gpio, crate::pin_functions::SIGNALS, now);
            self.links.events.update(6, a.next_event());
            self.dirty.links();
        }
        if !self.links.has_routes {
            return;
        }
        // A frame ending on this tick still sees the preceding mux configuration.

        let ports = &mut self.links;
        for (ip, port) in ports.spi.iter_mut().zip(&mut ports.spi_ports) {
            if port.has_routes() {
                ip.sync(now, port);
            }
        }
        for (ip, port) in ports.i2c.iter_mut().zip(&mut ports.i2c_ports) {
            if port.has_routes() {
                ip.sync(now, port);
            }
        }
        ports.refresh_deadline();
        self.dirty.links();
        self.deadline.set(None);
        self.refresh_links();
    }

    fn bus_route(
        ports: &[GpioPort],
        key: u16,
        signal: mimop::bus_component::BusSignal,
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
            crate::af::bus_af(port, pin, signal, id),
        )
    }
    pub fn bus_route_error(
        &self,
        key: u16,
        signal: mimop::bus_component::BusSignal,
        id: u8,
    ) -> Option<String> {
        Self::bus_route(&self.gpio, key, signal, id)
            .err()
            .map(RouteError::explain)
    }
    pub(super) fn refresh_links(&mut self) {
        for (i, spi) in self.links.spi.iter_mut().enumerate() {
            if spi.master_enabled() {
                spi.route_spi(
                    i,
                    &mut self.gpio,
                    crate::pin_functions::SIGNALS,
                    self.links.wire.as_ref().is_some_and(|w| w.observes(i)),
                );
            }
        }
        if !self.links.has_routes {
            return;
        }
        use mimop::bus_component::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, key, signal, id as u8 + 1).is_ok()
        };
        if let Some(w) = &mut self.links.i2c_wire {
            w.refresh(linked)
        }
        if let Some(wire) = &mut self.links.wire {
            wire.refresh(linked);
        }
        for (i, port) in self.links.spi_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| SpiLinks {
                    sck: linked(i, r.sck, Sck),
                    mosi: r.mosi.is_some_and(|k| linked(i, k, Mosi)),
                    miso: r.miso.is_some_and(|k| linked(i, k, Miso)),
                });
            }
        }
        for (i, port) in self.links.i2c_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| linked(i, r.scl, Scl) && linked(i, r.sda, Sda));
            }
        }
    }

    pub(super) fn refresh_cs(&mut self) {
        self.links
            .cs
            .sample(&mut self.links.spi_ports, |i| self.gpio[i].cs_levels());
    }
    fn sync_spi(&mut self, i: usize) {
        let now = self.link_time();
        if let Some((master, slave, j)) = self
            .links
            .wire
            .as_ref()
            .and_then(|w| w.pair(&mut self.links.spi, i))
        {
            master.sync_wired(now, slave);
            self.dirty.links |= 1 << j;
        } else {
            self.links.spi[i].sync(now, &mut self.links.spi_ports[i]);
        }
        self.links.spi[i].drive_spi(&mut self.gpio);
    }
    fn sync_i2c(&mut self, i: usize) {
        let now = self.link_time();
        if let Some(k) = i2c_line::sync(
            &mut self.links.i2c,
            i,
            now,
            &mut self.links.i2c_ports,
            self.links.i2c_wire.as_deref(),
        ) {
            self.dirty.links |= 1 << (3 + k);
            self.links
                .events
                .update(3 + k, self.links.i2c[k].next_event());
        }
    }
    pub(super) fn sync_due_links(&mut self) {
        if self
            .links
            .events
            .next()
            .is_none_or(|t| t > self.link_time())
        {
            return;
        }
        let now = self.link_time();
        if let Some(a) = &mut self.links.sai
            && a.next_event().is_some_and(|t| t <= now)
        {
            a.sync_gpio(now, &mut self.gpio);
            self.links.events.update(6, a.next_event());
            self.dirty.links();
        }
        for i in 0..3 {
            if self.links.spi[i].next_event().is_some_and(|t| t <= now) {
                self.sync_spi(i);
                self.links.events.update(i, self.links.spi[i].next_event());
                self.dirty.links |= 1 << i;
            }
            if self.links.i2c[i].next_event().is_some_and(|t| t <= now) {
                self.sync_i2c(i);
                self.links
                    .events
                    .update(3 + i, self.links.i2c[i].next_event());
                self.dirty.links |= 1 << (3 + i);
            }
        }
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
    pub(crate) fn attached_sai(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.links.sai.as_ref()?.attached(id)
    }
    pub fn sai_port(
        &mut self,
        i: usize,
        j: usize,
    ) -> Option<&mut mimop::components::audio::AudioPort> {
        if i > 1 || j > 1 {
            return None;
        }
        Some(
            self.links
                .sai
                .get_or_insert_with(Default::default)
                .port(i, j),
        )
    }
    fn bind_sai(&mut self) {
        let now = self.link_time();
        for i in 0..2 {
            let enabled = self.clocked((0x60, 21 + i as u8));
            let Some(a) = &mut self.links.sai else { return };
            if self.rcc.read(0x40) & (1 << (21 + i)) != 0 {
                a.reset(i, &mut self.gpio);
                continue;
            }
            a.gate(i, enabled);
            let ratio = self.rcc.sai_ratio(i);
            for j in 0..2 {
                a.kernel(i, j, ratio, false, now);
            }
        }
    }
    pub(super) fn access_sai(&mut self, i: usize, o: u32, lanes: u32, v: Option<u32>) -> u32 {
        let now = self.link_time();
        self.links.sai.get_or_insert_with(Default::default);
        self.bind_sai();
        let a = self.links.sai.as_mut().unwrap();
        let result = if let Some(v) = v {
            let error = {
                let err = a.write(i, o, v, lanes, now).err();
                if err.is_none() && matches!(o, 4 | 36) {
                    a.route(
                        i,
                        usize::from(o == 36),
                        &mut self.gpio,
                        crate::pin_functions::SIGNALS,
                        now,
                    );
                }
                err
            };
            if let Some(e) = error {
                self.attention
                    .set_unsupported(format!("unsupported STM32L476 {e}"));
            }
            0
        } else {
            a.read(i, o)
        };
        self.links.events.update(6, a.next_event());
        self.dirty.links();
        result
    }
    pub(super) fn bind_links(&mut self) {
        self.bind_sai();
        self.dirty.links();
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
    pub(super) fn sample_links(&self, nvic: &mut Nvic, dirty: u8) {
        if let Some(a) = &self.links.sai {
            for i in 0..2 {
                nvic.set_line(74 + i, a.irq(i));
            }
        }
        for i in mimop_stm32_common::boundary::indices(dirty.into()) {
            if i < 3 {
                let id = SpiId::ALL[i];
                nvic.set_line(
                    id.irq(),
                    self.clocked(id.gate()) && self.links.spi[id.index()].irq_line(),
                );
                continue;
            }
            let id = I2cId::ALL[i - 3];
            let i2c = &self.links.i2c[id.index()];
            let enabled = self.clocked(id.gate()) || self.power.stopped() && i2c.wake_enabled();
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
        self.dirty.links |= 1 << id.index();
        self.deadline.set(None);
        let spi = &mut self.links.spi[id.index()];
        let result = if let Some(v) = value {
            spi.write(off, v, lanes, now);
            if matches!(off, 0 | 4 | 28) {
                spi.route_spi(
                    id.index(),
                    &mut self.gpio,
                    crate::pin_functions::SIGNALS,
                    self.links
                        .wire
                        .as_ref()
                        .is_some_and(|w| w.observes(id.index())),
                );
            }
            spi.drive_spi(&mut self.gpio);
            if self
                .links
                .wire
                .as_ref()
                .is_some_and(|w| w.observes(id.index()))
            {
                spi.observe_frame();
            }
            if let Some(reason) = spi.unsupported() {
                self.attention
                    .set_unsupported(format!("unsupported STM32L476 {} {reason}", id.name()));
            }
            0
        } else {
            spi.read_lanes(off, lanes, now)
        };
        self.links.events.update(id.index(), spi.next_event());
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
            self.dirty.links |= 1 << (3 + id.index());
            self.deadline.set(None);
        }
        let i2c = &mut self.links.i2c[id.index()];
        let result = if let Some(v) = value {
            i2c.write(off, v, lanes, now);
            if let Some(reason) = i2c.unsupported() {
                self.attention
                    .set_unsupported(format!("unsupported STM32L476 {} {reason}", id.name()));
            }
            0
        } else {
            i2c.read(off, now)
        };
        self.links.events.update(3 + id.index(), i2c.next_event());
        result
    }
    pub(super) fn validate_links(&self) -> Result<(), StateError> {
        if self.links.sai.as_ref().is_some_and(|a| !a.valid(2)) {
            return Err(StateError::InvalidState("SAI".into()));
        }
        for id in SpiId::ALL {
            let i = id.index();
            self.links.spi[i].validate_restored()?;
            self.links.i2c[i].validate_restored()?;
            self.links.spi_ports[i].validate_restored()?;
            self.links.i2c_ports[i].validate_restored()?;
            if self.links.spi[i].instance() != id
                || self.links.spi_ports[i]
                    .components()
                    .iter()
                    .any(|d| match d.cs {
                        None => !d.selected,
                        Some(key) => {
                            key >= 128
                                || d.selected
                                    == (self.gpio[key as usize / 16].cs_levels()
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

use mimop_stm32_common::ip::i2c_line;

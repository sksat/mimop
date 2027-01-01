use super::{GpioPort, PortId, Rcc, Stm32g071Bus, Tick};
use crate::{
    dma_map::{self, Serial},
    gpio::{Pad, pad_key},
    i2c::{self, I2cComponent, I2cId, I2cPort, I2cRoute},
    spi::{self, SpiComponent, SpiId, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use Serial::*;
use mimop::components::bus_wiring::RouteError;
use mimop::state::RestoreState;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SerialBuses {
    pub(super) spi: [spi::Spi; 2],
    pub(super) i2c: [i2c::I2c; 2],
    #[serde(skip)]
    pub(super) events: mimop_stm32_common::boundary::Deadlines<4>,
    #[serde(skip)]
    irq_levels: u32,
    #[serde(skip)]
    pub(super) dirty: u8,
    #[serde(skip)]
    pub(super) has_routes: bool,
    #[serde(skip)]
    cs: mimop_stm32_common::ip::spi_cs::ChipSelects,
    i2c_wire: Option<Box<i2c_line::Wire>>,
    wire: Option<Box<mimop_stm32_common::ip::spi_cs::Wire>>,
    spi_ports: [SpiPort; 2],
    i2c_ports: [I2cPort; 2],
}

// Peripheral snapshots must be independent of cache warmth after restore.
impl std::fmt::Debug for SerialBuses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SerialBuses")
            .field("spi", &self.spi)
            .field("i2c", &self.i2c)
            .field("spi_ports", &self.spi_ports)
            .field("i2c_ports", &self.i2c_ports)
            .finish()
    }
}

impl Serial {
    pub(super) fn enabled(self, rcc: &Rcc) -> bool {
        let (reg, bit) = match self {
            Spi(id) => id.gate(),
            I2c(id) => id.gate(),
        };
        rcc.gate(reg, bit)
    }
    fn data(self, tx: bool) -> u32 {
        match self {
            Spi(id) => id.base() + spi::reg::DR,
            I2c(id) => id.base() + if tx { i2c::reg::TXDR } else { i2c::reg::RXDR },
        }
    }
}
impl SerialBuses {
    pub(super) fn new() -> Self {
        Self {
            spi: SpiId::ALL.map(spi::Spi::new),
            i2c: [i2c::I2c::new(), i2c::I2c::basic()],
            events: Default::default(),
            irq_levels: 0,
            dirty: 15,
            cs: Default::default(),
            has_routes: false,
            wire: None,
            i2c_wire: None,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
        }
    }
    pub(super) fn valid(&self) -> bool {
        self.spi
            .iter()
            .zip(SpiId::ALL)
            .all(|(s, id)| s.instance() == id && s.validate_restored().is_ok())
            && self.i2c.iter().all(|i| i.validate_restored().is_ok())
            && self.i2c_ports.iter().all(|p| p.validate_restored().is_ok())
            && self.spi_ports.iter().all(|p| {
                p.validate_restored().is_ok()
                    && p.components()
                        .iter()
                        .all(|d| d.cs.is_none_or(|k| usize::from(k) < 16 * PortId::ALL.len()))
            })
    }
    pub(super) fn decode(base: u32) -> Option<Serial> {
        SpiId::ALL
            .into_iter()
            .find(|id| id.base() == base)
            .map(Spi)
            .or_else(|| I2cId::ALL.into_iter().find(|id| id.base() == base).map(I2c))
    }
    fn refresh_deadline(&mut self) {
        self.events.invalidate_all();
        self.events.refresh(|i| {
            if i < 2 {
                self.spi[i].next_event()
            } else {
                self.i2c[i - 2].next_event()
            }
        });
        self.dirty = 15;
    }
    pub(super) fn sync(&mut self, now: Tick) {
        if self.events.next().is_none_or(|t| t > now) {
            return;
        }
        for i in 0..4 {
            if self.events.at(i).is_none_or(|t| t > now) {
                continue;
            }
            let next = if i < 2 {
                if let Some((master, slave, j)) =
                    self.wire.as_ref().and_then(|w| w.pair(&mut self.spi, i))
                {
                    master.sync_wired(now, slave);
                    self.dirty |= 1 << j;
                } else {
                    self.spi[i].sync(now, &mut self.spi_ports[i]);
                }
                self.spi[i].next_event()
            } else {
                let j = i - 2;
                if let Some(k) = i2c_line::sync(
                    &mut self.i2c,
                    j,
                    now,
                    &mut self.i2c_ports,
                    self.i2c_wire.as_deref(),
                ) {
                    self.dirty |= 1 << (2 + k);
                    self.events.update(2 + k, self.i2c[k].next_event());
                }
                self.i2c[j].next_event()
            };
            self.events.update(i, next);
            self.dirty |= 1 << i;
        }
    }
    pub(super) fn clocks(&mut self, rcc: &Rcc, now: Tick) {
        let div = rcc.hclk_hz() / rcc.pclk_hz();
        for id in SpiId::ALL {
            let s = &mut self.spi[id.index()];
            let (reg, bit) = id.gate();
            if rcc.read(reg - 0x10) & (1 << bit) != 0 {
                s.reset();
            }
            s.set_apb_divider(div, now);
            s.set_clock_enabled(Spi(id).enabled(rcc), now);
            if s.i2s_selected() {
                s.i2s_kernel(rcc.i2s_ratio(), now);
            }
        }
        for id in I2cId::ALL {
            let s = &mut self.i2c[id.index()];
            let (reg, bit) = id.gate();
            if rcc.read(reg - 0x10) & (1 << bit) != 0 {
                s.reset();
            }
            s.set_apb_divider(div, now);
            let mut enabled = I2c(id).enabled(rcc);
            if id == I2cId::I2c1 {
                let kernel = rcc.i2c1_kernel_hz();
                s.set_kernel_ratio(rcc.hclk_hz(), kernel);
                enabled &= kernel != 0;
            }
            s.set_clock_enabled(enabled, now);
        }
        self.refresh_deadline();
    }
    pub(super) fn inherit(&mut self, old: &mut Self, now: Tick) {
        old.sync(now);
        for (new, old) in self.spi.iter_mut().zip(&mut old.spi) {
            new.inherit_audio(old);
        }
        self.wire = old.wire.take();
        self.i2c_wire = old.i2c_wire.take();
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.has_routes = old.has_routes;
        self.cs.rebuild(&self.spi_ports);
    }
    pub(super) fn rebuild_caches(&mut self) {
        self.refresh_deadline();
        self.has_routes = self.i2c_wire.is_some()
            || self.wire.is_some()
            || self.spi_ports.iter().any(SpiPort::has_routes)
            || self.i2c_ports.iter().any(I2cPort::has_routes);
        self.cs.rebuild(&self.spi_ports);
    }
    pub(super) fn select_port(&mut self, gpio: &[GpioPort; 5], i: usize) {
        if self.cs.mask(i) != 0 {
            self.cs.publish(&mut self.spi_ports, i, gpio[i].cs_levels());
        }
    }
    pub(super) fn select(&mut self, gpio: &[GpioPort; 5]) {
        self.cs.sample(&mut self.spi_ports, |i| gpio[i].cs_levels());
    }
    pub(super) fn peek(&self, id: Serial, o: u32, lanes: u32, now: Tick) -> u32 {
        match id {
            Spi(id) => self.spi[id.index()].clone().read_lanes(o & !3, lanes, now),
            I2c(id) => self.i2c[id.index()].clone().read(o & !3, now),
        }
    }
}

impl Stm32g071Bus {
    pub(super) fn spi_dma_complete(&mut self, address: u32, tx: bool) {
        if let Some(id) = SpiId::ALL
            .into_iter()
            .find(|id| id.base() + spi::reg::DR == address)
        {
            self.serial.spi[id.index()].dma_complete(tx);
        }
    }
    pub fn set_i2c_smba(&mut self, id: I2cId, low: bool) {
        let i = id.index();
        self.serial.i2c[i].smba(low);
        self.serial.dirty |= 1 << (2 + i);
        self.invalidate_event_cache();
    }
    pub fn i2c_smba_low(&self, id: I2cId) -> bool {
        self.serial.i2c[id.index()].drives_smba()
    }
    pub fn wire_i2c(
        &mut self,
        master: (u8, [u16; 2]),
        slave: (u8, [u16; 2]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.serial.i2c_wire = Some(i2c_line::Wire::new(master, slave, self.serial.i2c.len())?);
        self.serial.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.tick;
        i2c_line::submit(&mut self.serial.i2c, x, now, hz)?;
        self.serial.refresh_deadline();
        self.invalidate_event_cache();
        Ok(())
    }
    pub fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        i2c_line::result(&mut self.serial.i2c)
    }
    pub fn wire_spi(
        &mut self,
        master: (u8, [u16; 3]),
        slave: (u8, [u16; 3]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.serial.wire = Some(mimop_stm32_common::ip::spi_cs::Wire::new(master, slave, 2)?);
        self.serial.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.tick;
        mimop_stm32_common::ip::spi::External::submit(
            &mut self.serial.spi,
            self.serial.wire.as_deref(),
            x,
            now,
            hz,
            |spi| (spi.bits(), &mut spi.external),
        )?;
        self.serial.refresh_deadline();
        Ok(())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        mimop_stm32_common::ip::spi::External::take_next(
            self.serial.spi.iter_mut().map(|spi| &mut spi.external),
        )
    }
    /// Instance connection ignores AF routing. Only active-low CS samples a pad.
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
        let port = &mut self.serial.spi_ports[id.index()];
        let i = if let Some(r) = route {
            self.serial.has_routes = true;
            port.attach_routed(model, key, r)
        } else {
            port.attach(model, key)
        };
        self.serial.cs.rebuild(&self.serial.spi_ports);
        self.serial.select(&self.gpio);

        if route.is_some() {
            self.refresh_links();
        }
        i
    }
    pub fn i2s_input(&mut self, id: SpiId, ck: bool, ws: bool, sd: bool) -> Option<bool> {
        let output = self.serial.spi[id.index()].i2s_input(ck, ws, sd, self.tick);
        self.serial.dirty |= 1 << id.index();
        self.invalidate_event_cache();
        super::dma_channel::service(self, 0);
        output
    }
    pub(crate) fn attached_audio(&self, id: SpiId) -> Option<&mimop::components::audio::AudioPort> {
        self.serial.spi[id.index()].attached_audio()
    }
    pub(crate) fn attach_audio(
        &mut self,
        id: SpiId,
        route: Vec<(mimop::bus_component::BusSignal, u16)>,
    ) -> Result<(), String> {
        let s = &mut self.serial.spi[id.index()];
        s.attach_audio(route)?;
        s.route_i2s(id.index(), &mut self.gpio, crate::pin_functions::SIGNALS);
        Ok(())
    }
    pub fn audio_port(&mut self, id: SpiId) -> Option<&mut mimop::components::audio::AudioPort> {
        self.serial.spi[id.index()].audio_port()
    }
    pub(super) fn spi_external(&mut self, key: usize) {
        let t = self.tick;
        if matches!(key, 12 | 41)
            && mimop_stm32_common::pin_functions::clock_input(
                crate::pin_functions::SIGNALS,
                &self.gpio,
                key,
                "I2S_CKIN",
            )
        {
            if self.serial.spi[0].i2s_ckin(t, None) {
                self.serial.spi[0].drive_i2s(&mut self.gpio);
                self.serial.dirty |= 1;
                self.invalidate_event_cache();
                super::dma_channel::service(self, 0);
            }
            return;
        }
        if let Some(i) = mimop_stm32_common::ip::spi::sample_external(
            &mut self.serial.spi,
            &mut self.gpio,
            crate::pin_functions::SIGNALS,
            key,
            t,
        ) {
            self.serial
                .events
                .update(i, self.serial.spi[i].next_event());
            self.serial.dirty |= 1 << i;
            self.invalidate_event_cache();
            super::dma_channel::service(self, 0);
        }
    }
    /// Observe the active master transfer without driving MISO.
    pub fn observe_spi_transfer(&mut self, id: SpiId) -> Option<Tick> {
        let i = id.index();
        let now = self.tick;
        if !self.serial.spi[i].master_enabled()
            || self.serial.wire.as_ref().is_some_and(|w| w.observes(i))
        {
            return self.serial.spi[i].next_event();
        }
        self.serial.spi[i].observe_frame();
        self.serial.spi[i].route_spi(i, &mut self.gpio, crate::pin_functions::SIGNALS, false);
        self.serial.spi[i].sync(now, &mut self.serial.spi_ports[i]);
        self.serial.spi[i].drive_spi(&mut self.gpio);
        let due = self.serial.spi[i].next_event();
        self.serial.events.update(i, due);
        self.serial.dirty |= 1 << i;
        self.invalidate_event_cache();
        due
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.serial.spi_ports[id.index()]
    }
    /// Instance connection ignores SCL and SDA pad configuration.
    pub fn attach_i2c_component(&mut self, id: I2cId, model: I2cComponent) -> usize {
        self.serial.i2c_ports[id.index()].attach(model)
    }
    pub fn attach_i2c_component_routed(
        &mut self,
        id: I2cId,
        model: I2cComponent,
        (scl, sda): (Pad, Pad),
    ) -> usize {
        let n = self.serial.i2c_ports[id.index()].attach_routed(
            model,
            I2cRoute {
                scl: pad_key(scl),
                sda: pad_key(sda),
            },
        );
        self.serial.has_routes = true;
        self.refresh_links();
        n
    }

    pub(super) fn reroute_ports(&mut self) {
        if !self.serial.has_routes {
            return;
        }
        // A frame ending on this tick still sees the preceding mux configuration.
        let now = self.tick;
        let ports = &mut self.serial;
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
        self.invalidate_event_cache();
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
        for (i, spi) in self.serial.spi.iter_mut().enumerate() {
            if spi.master_enabled() {
                spi.route_spi(
                    i,
                    &mut self.gpio,
                    crate::pin_functions::SIGNALS,
                    self.serial.wire.as_ref().is_some_and(|w| w.observes(i)),
                );
            }
        }
        if !self.serial.has_routes {
            return;
        }
        use mimop::bus_component::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, key, signal, id as u8 + 1).is_ok()
        };
        if let Some(w) = &mut self.serial.i2c_wire {
            w.refresh(linked)
        }
        if let Some(wire) = &mut self.serial.wire {
            wire.refresh(linked);
        }
        for (i, port) in self.serial.spi_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| SpiLinks {
                    sck: linked(i, r.sck, Sck),
                    mosi: r.mosi.is_some_and(|k| linked(i, k, Mosi)),
                    miso: r.miso.is_some_and(|k| linked(i, k, Miso)),
                });
            }
        }
        for (i, port) in self.serial.i2c_ports.iter_mut().enumerate() {
            if port.has_routes() {
                port.refresh_links(|r| linked(i, r.scl, Scl) && linked(i, r.sda, Sda));
            }
        }
    }

    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.serial.i2c_ports[id.index()]
    }
    // ARMv6-M NVIC stores pending bits but does not retain input levels.
    pub(crate) fn serial_irq_levels(&mut self) -> u32 {
        let dirty = std::mem::take(&mut self.serial.dirty);
        for i in mimop_stm32_common::boundary::indices(dirty.into()) {
            let (irq, high) = if i < 2 {
                let id = SpiId::ALL[i];
                (
                    id.irq(),
                    Spi(id).enabled(&self.rcc) && self.serial.spi[i].irq_line(),
                )
            } else {
                let id = I2cId::ALL[i - 2];
                (
                    id.irq(),
                    I2c(id).enabled(&self.rcc) && self.serial.i2c[i - 2].irq_line(),
                )
            };
            self.serial.irq_levels =
                (self.serial.irq_levels & !(1 << irq)) | (u32::from(high) << irq);
        }
        self.serial.irq_levels
    }
    pub(super) fn serial_access(
        &mut self,
        id: Serial,
        o: u32,
        lanes: u32,
        value: Option<u32>,
    ) -> u32 {
        if let I2c(bus) = id
            && value.is_none()
            && o & !3 == i2c::reg::ISR
            && self
                .serial
                .events
                .at(2 + bus.index())
                .is_none_or(|d| d > self.tick)
        {
            return if id.enabled(&self.rcc) {
                self.serial.i2c[bus.index()].isr()
            } else {
                0
            };
        }
        // A pure SR poll cannot move the shifter deadline or change an IRQ.
        if let Spi(bus) = id
            && value.is_none()
            && o & !3 == spi::reg::SR
            && self
                .serial
                .events
                .at(bus.index())
                .is_none_or(|end| end > self.tick)
            && let Some(sr) = self.serial.spi[bus.index()].poll_status()
        {
            return if id.enabled(&self.rcc) { sr } else { 0 };
        }
        let result = self.access_register(id, o, lanes, value);
        let (i, due) = match id {
            Spi(id) => (id.index(), self.serial.spi[id.index()].next_event()),
            I2c(id) => (2 + id.index(), self.serial.i2c[id.index()].next_event()),
        };
        self.serial.events.update(i, due);
        self.serial.dirty |= 1 << i;
        result
    }
    fn access_register(&mut self, id: Serial, o: u32, lanes: u32, value: Option<u32>) -> u32 {
        let now = self.tick;
        let o = o & !3;
        let enabled = id.enabled(&self.rcc);
        let reason = match id {
            Spi(id) => {
                let i = id.index();
                let s = &mut self.serial.spi[i];
                s.sync(now, &mut self.serial.spi_ports[i]);
                if !enabled {
                    return 0;
                }
                let Some(v) = value else {
                    return s.read_lanes(o, lanes, now);
                };
                if o == 28 {
                    s.release_i2s(&mut self.gpio);
                }
                s.write(o, v, lanes, now);
                if matches!(o, 0 | 4 | 28) {
                    s.route_spi(
                        i,
                        &mut self.gpio,
                        crate::pin_functions::SIGNALS,
                        self.serial.wire.as_ref().is_some_and(|w| w.observes(i)),
                    );
                }
                s.drive_spi(&mut self.gpio);
                if matches!(o, 28 | 32) && s.i2s_selected() {
                    s.route_i2s(i, &mut self.gpio, crate::pin_functions::SIGNALS);
                }
                if self.serial.wire.as_ref().is_some_and(|w| w.observes(i)) {
                    s.observe_frame();
                }
                if o == spi::reg::I2SCFGR && s.i2s_selected() {
                    s.i2s_kernel(self.rcc.i2s_ratio(), now);
                }
                s.unsupported()
            }
            I2c(id) => {
                let i = id.index();
                if self.serial.i2c_wire.is_some() {
                    self.serial.sync(now);
                } else {
                    self.serial.i2c[i].sync(now, &mut self.serial.i2c_ports[i]);
                }
                let s = &mut self.serial.i2c[i];
                if !enabled {
                    return 0;
                }
                let Some(v) = value else {
                    return s.read(o, now);
                };
                s.write(o, v, lanes, now);
                s.unsupported()
            }
        };
        if let Some(reason) = reason {
            self.attention
                .set_unsupported(format!("unsupported STM32G071 {id:?} {reason}"));
        }
        0
    }
    pub(super) fn validate_mux(&mut self, ch: usize) {
        let Some(req) = self.dmamux.selected_request(ch) else {
            return;
        };
        if let Some((id, tx)) = dma_map::serial_request(req) {
            use mimop_stm32_common::ip::dma_channel::{bit::*, reg::*};
            let off = CHANNEL_BASE + CHANNEL_STRIDE * ch as u32;
            let ccr = self.dma.read(off);
            if self.dma.read(off + 8) != id.data(tx)
                || (ccr & DIR != 0) != tx
                || ccr & (MEM2MEM | PINC) != 0
            {
                self.attention.set_unsupported(format!(
                    "unsupported STM32G071 DMA address or direction for request {req}"
                ));
            }
        } else if dma_map::timer_request(req).is_none()
            && req != 5
            && dma_map::usart_request(req).is_none()
        {
            self.attention
                .set_unsupported(format!("unsupported STM32G071 DMAMUX request {req}"));
        }
    }
    pub(super) fn serial_dma(&self, id: Serial, tx: bool) -> bool {
        id.enabled(&self.rcc)
            && match id {
                Spi(id) => {
                    let s = &self.serial.spi[id.index()];
                    if tx {
                        s.tx_dma_request()
                    } else {
                        s.rx_dma_request()
                    }
                }
                I2c(id) => {
                    let s = &self.serial.i2c[id.index()];
                    if tx {
                        s.tx_dma_request()
                    } else {
                        s.rx_dma_request()
                    }
                }
            }
    }
}

use mimop_stm32_common::ip::i2c_line;

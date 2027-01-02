//! Instance connections bypass the alternate-function mux. CS observes pad levels.
use super::*;
use mimop_stm32_common::ip::spdifrx::Receiver;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Audio {
    spi_cycles: [u64; 3],
    waiting_ckin: u8,
    rx: Option<Receiver>,
    pub(super) sai: mimop_stm32_common::ip::sai::Fabric,
}
const SAI_IRQ: [usize; 4] = [87, 91, 114, 146];
const SPDIF_GATE: (u32, u32) = (crate::rcc::registers::APB1LENR, 16);
use crate::nvic::Nvic;
use crate::{
    gpio::{Pad, pad_key},
    i2c::{I2c, I2cComponent, I2cPort, I2cRoute},
    spi::{Spi, SpiComponent, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use mimop::components::bus_wiring::RouteError;
use mimop::state::{RestoreState, StateError};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Links {
    pub(super) audio: Option<Box<Audio>>,
    pub(super) spi: [Spi; 6],
    pub(super) i2c: [I2c; 4],
    #[serde(skip)]
    deadline: Option<Tick>,
    #[serde(skip)]
    pub(super) events: mimop_stm32_common::boundary::Deadlines<10>,
    #[serde(skip)]
    pub(super) dirty: u16,
    #[serde(skip)]
    pub(super) has_routes: bool,
    #[serde(skip)]
    cs: mimop_stm32_common::ip::spi_cs::ChipSelects,
    i2c_wire: Option<Box<i2c_line::Wire>>,
    wire: Option<Box<mimop_stm32_common::ip::spi_cs::Wire>>,
    spi_ports: [SpiPort; 6],
    i2c_ports: [I2cPort; 4],
}
impl Links {
    pub(super) fn new() -> Self {
        Self {
            audio: None,
            spi: SpiId::ALL.map(Spi::new),
            i2c: Default::default(),
            deadline: None,
            events: Default::default(),
            dirty: 0x3ff,
            has_routes: false,
            cs: Default::default(),
            wire: None,
            i2c_wire: None,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
        }
    }
    pub(super) fn inherit_ports(&mut self, old: &mut Self) {
        for (spi, previous) in self.spi.iter_mut().zip(&mut old.spi) {
            spi.inherit_audio(previous);
        }
        if let Some(a) = old.audio.take() {
            let mut sai = a.sai;
            sai.reset_all();
            self.audio = Some(Box::new(Audio {
                sai,
                ..Default::default()
            }));
        }
        self.wire = old.wire.take();
        self.i2c_wire = old.i2c_wire.take();
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.rebuild_port_caches();
    }
    fn refresh_deadline(&mut self, other: Option<Tick>) {
        self.deadline = mimop_stm32_common::boundary::earliest(self.events.next(), other);
    }
    fn earliest_phase(&self) -> Option<Tick> {
        self.spi
            .iter()
            .filter_map(Spi::next_event)
            .chain(self.i2c.iter().filter_map(I2c::next_event))
            .min()
    }
    pub(super) fn deadline(&self) -> Option<Tick> {
        self.deadline
    }
    fn rebuild_port_caches(&mut self) {
        self.has_routes = self
            .spi
            .iter()
            .any(|s| s.attached_audio().is_some_and(|a| !a.route().is_empty()))
            || self.i2c_wire.is_some()
            || self.wire.is_some()
            || self.spi_ports.iter().any(SpiPort::has_routes)
            || self.i2c_ports.iter().any(I2cPort::has_routes);
        self.cs.rebuild(&self.spi_ports);
    }
}
impl Stm32h743Bus {
    pub fn set_i2c_smba(&mut self, id: I2cId, low: bool) {
        let i = id.index();
        self.links.i2c[i].smba(low);
        self.links.dirty |= 1 << (6 + i);
        self.links_dirty = true;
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
        let now = self.now;
        let i = i2c_line::submit(&mut self.links.i2c, x, now, hz)?;
        self.links.events.invalidate(1 << (6 + i));
        self.links_dirty = true;
        self.refresh_link_deadline();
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
        self.links.wire = Some(mimop_stm32_common::ip::spi_cs::Wire::new(master, slave, 6)?);
        self.links.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.now;
        let i = mimop_stm32_common::ip::spi::External::submit(
            &mut self.links.spi,
            self.links.wire.as_deref(),
            x,
            now,
            hz,
            |spi| (spi.bits(), &mut spi.external),
        )?;
        self.links.spi[i].select_external();
        self.links.dirty |= 1 << i;
        self.links_dirty = true;
        self.links.events.invalidate(1 << i);
        self.refresh_link_deadline();
        self.deadline.set(None);
        Ok(())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        mimop_stm32_common::ip::spi::External::take_next(
            self.links.spi.iter_mut().map(|spi| &mut spi.external),
        )
    }

    pub(super) fn rebuild_link_events(&mut self) {
        self.links.events.invalidate_all();
        self.links.dirty = 0x3ff;
        self.links_dirty = true;
        self.refresh_link_deadline();
    }
    pub(super) fn refresh_link_deadline(&mut self) {
        self.links.events.refresh(|i| {
            if i < 6 {
                self.links.spi[i].next_event()
            } else {
                self.links.i2c[i - 6].next_event()
            }
        });
        let security = self.security.as_ref().and_then(|s| s.due);
        self.links.refresh_deadline(
            security
                .into_iter()
                .chain(self.qspi.due)
                .chain(self.links.audio.as_ref().and_then(|a| a.sai.next_event()))
                .chain(
                    self.links
                        .audio
                        .as_ref()
                        .and_then(|a| a.rx.as_ref()?.next_event()),
                )
                .min(),
        );
    }
    pub(crate) fn rebuild_links(&mut self) {
        self.security_changed();
        self.qspi_changed();
        self.links.rebuild_port_caches();
        self.refresh_links();
        self.rebuild_link_events();
        self.deadline.set(None);
    }
    pub(crate) fn inherit_ports(&mut self, old: &mut Self) {
        std::mem::swap(&mut self.eth, &mut old.eth);
        self.eth.reset(self.now, self.rcc.clocks().cpu_hz.into());
        old.qspi.reset();
        std::mem::swap(&mut self.qspi, &mut old.qspi);
        self.inherit_fdcan(old);
        self.links.inherit_ports(&mut old.links);
        self.reroute_ports();
        self.dirty_ports = 0x7ff;
        self.sample_ports();
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.links.spi_ports[id.index()]
    }
    pub fn detach_bus_components(&mut self) {
        // Frames in flight finish against the components that were wired when they started.
        self.sync_due_links();
        self.unplug_ethernet();
        self.qspi.detach();
        self.take_ethernet_frames();
        for s in &mut self.links.spi {
            s.detach_audio();
        }
        self.links.spi_ports = Default::default();
        self.links.i2c_ports = Default::default();
        self.rebuild_links();
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.links.i2c_ports[id.index()]
    }
    /// CS is active low. With no GPIO specified the component is always selected.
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
            let i = port as usize;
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
        if let Some(a) = &mut self.links.audio {
            a.sai
                .reroute(&mut self.gpio, crate::pin_functions::SIGNALS, self.now);
            self.links_dirty = true;
            self.refresh_link_deadline();
        }
        if !self.links.has_routes {
            return;
        }
        // A frame ending on this tick still sees the preceding mux configuration.
        self.sync_due_links();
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
        if !self.links.has_routes {
            return;
        }
        use mimop::bus_component::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, key, signal, id as u8 + 1).is_ok()
        };
        for (i, s) in self.links.spi[..3].iter_mut().enumerate() {
            if s.attached_audio().is_some() {
                s.audio_port().refresh(|sig, key| linked(i, key, sig));
            }
        }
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

    pub(super) fn refresh_cs(&mut self, port: usize) {
        if self.links.cs.mask(port) != 0 {
            let levels = self.gpio[port].cs_levels();
            // A frame ending on this edge belongs to the old selection.
            self.sync_due_links();
            self.links
                .cs
                .publish(&mut self.links.spi_ports, port, levels);
        }
    }
    pub(crate) fn attached_audio(&self, id: SpiId) -> Option<&mimop::components::audio::AudioPort> {
        self.links.spi[id.index()].attached_audio()
    }
    pub fn audio_port(&mut self, id: SpiId) -> Option<&mut mimop::components::audio::AudioPort> {
        (id.index() < 3).then(|| self.links.spi[id.index()].audio_port())
    }

    fn drive_audio(&mut self, i: usize) -> bool {
        use crate::spi::{bit::*, reg};
        let s = &self.links.spi[i];
        let r = &self.routes.spi[i];
        let pins = s.audio_pins();
        let master = s.audio_master();
        let cfg = s.peek(reg::I2SCFGR).unwrap();
        let mode = (cfg >> 1) & 7;
        let tx = matches!(mode, 0 | 2 | 4 | 5) && s.peek(reg::CR1).unwrap() & CR1_SPE != 0;
        let mut dirty = 0;
        let mut drive = |pad: Option<(usize, usize)>, value| {
            if let Some((port, pin)) = pad {
                self.gpio[port].set_af_output(pin, value);
                dirty |= 1 << port;
            }
        };
        drive(
            r.mck,
            (master && cfg & I2SCFGR_MCKOE != 0).then_some(pins.mck),
        );
        drive(r.clock, master.then_some(pins.ck));
        drive(r.mosi, tx.then_some(pins.sd));
        for &pad in &self.routes.nss[i] {
            drive(Some(pad), master.then_some(pins.ws));
        }
        self.dirty_ports |= dirty;
        dirty != 0
    }

    pub(super) fn sample_spi_inputs(&mut self, dirty: &mut u16) {
        use crate::spi::{bit::*, reg};
        for (i, pads) in self.routes.nss.iter().enumerate() {
            let route = &self.routes.spi[i];
            if self
                .links
                .wire
                .as_ref()
                .is_some_and(|w| w.connected_slave() == Some(i))
            {
                continue;
            }
            let spi = &mut self.links.spi[i];
            let cfg = spi.peek(reg::CFG2).unwrap();
            let level =
                |(port, pin): (usize, usize)| self.gpio[port].pad_levels() & (1 << pin) != 0;
            let high = cfg & CFG2_SSIOP != 0;
            let active = pads.iter().any(|&pad| level(pad) == high);
            if spi.is_audio() {
                if spi.audio_master() {
                    continue;
                }
                let (Some(ck), Some(&ws)) = (route.clock, pads.first()) else {
                    continue;
                };
                spi.audio_edge(
                    self.now,
                    level(ck),
                    level(ws),
                    route.miso.is_some_and(level),
                );
                if let Some((port, pin)) = route.mosi
                    && spi.peek(reg::CR1).unwrap() & CR1_SPE != 0
                    && !matches!((spi.peek(reg::I2SCFGR).unwrap() >> 1) & 7, 1 | 3)
                {
                    self.gpio[port].set_af_output(pin, Some(spi.audio_pins().sd));
                    *dirty |= 1 << port;
                }
            } else if cfg & CFG2_MASTER != 0 {
                if !active || !spi.master_conflict() {
                    continue;
                }
                self.links.events.invalidate(1 << i);
            } else if let Some(clock) = route.clock {
                let input = if cfg & CFG2_COMM_MASK == CFG2_COMM_MASK {
                    route.miso
                } else {
                    route.mosi
                };
                let output = spi.slave_pads_at(
                    self.now,
                    active == high,
                    level(clock),
                    input.is_some_and(level),
                );
                self.links.events.invalidate(1 << i);
                if let Some((port, pin)) = route.miso {
                    self.gpio[port].set_af_output(pin, output);
                    *dirty |= 1 << port;
                }
            } else {
                continue;
            }
            self.links.dirty |= 1 << i;
            self.links_dirty = true;
            self.deadline.set(None);
        }
        self.refresh_link_deadline();
    }

    pub(super) fn drive_nss(&mut self, i: usize) -> bool {
        use crate::spi::{bit::*, reg};
        if self.links.spi[i].is_audio() {
            return self.drive_audio(i);
        }
        if self.routes.nss[i].is_empty() {
            return false;
        }
        let controller = &self.links.spi[i];
        let cfg = controller.peek(reg::CFG2).unwrap();
        if cfg & (CFG2_MASTER | CFG2_SP_MASK) == CFG2_MASTER | (1 << CFG2_SP_SHIFT) {
            if !controller.observing_edges() {
                for &(p, n) in &self.routes.nss[i] {
                    self.gpio[p].set_af_output(n, Some(false));
                    self.dirty_ports |= 1 << p;
                }
            }
            return true;
        }
        let output = cfg & (CFG2_MASTER | CFG2_SSOE | CFG2_SSM) == CFG2_MASTER | CFG2_SSOE;
        let active = controller.nss_active();
        let active_high = cfg & CFG2_SSIOP != 0;
        for &(port, pin) in &self.routes.nss[i] {
            self.gpio[port].set_af_output(pin, output.then_some(active == active_high));
            self.dirty_ports |= 1 << port;
        }
        true
    }
    pub(crate) fn board_spi_pads(
        &self,
        id: SpiId,
        master: bool,
    ) -> Result<crate::mb1364::SerialPads, &'static str> {
        use crate::spi::{bit::*, reg};
        let i = id.index();
        let spi = &self.links.spi[i];
        let cfg = spi.peek(reg::CFG2).unwrap();
        let audio = spi.is_audio();
        let output = if audio {
            spi.audio_master()
        } else {
            cfg & CFG2_MASTER != 0
        };
        if master != output
            || spi.peek(reg::CR1).unwrap() & CR1_SPE == 0
            || !audio
                && (cfg & (CFG2_COMM_MASK | CFG2_SSM | CFG2_SP_MASK) != 0
                    || master && cfg & CFG2_SSOE == 0)
        {
            return Err("expected enabled SPI full duplex with hardware NSS or I2S master/slave");
        }
        if self
            .links
            .wire
            .as_ref()
            .is_some_and(|w| w.observes(i) || w.connected_slave() == Some(i))
            || !self.links.spi_ports[i].components().is_empty()
            || spi.external.is_some()
        {
            return Err("SPI already connected");
        }
        let r = &self.routes.spi[i];
        let key = |pad: Option<(usize, usize)>| match pad {
            Some((port, pin)) if port < 4 => Ok((16 * port + pin) as u8),
            _ => Err("missing SPI alternate function on PA through PD"),
        };
        let [select] = self.routes.nss[i].as_slice() else {
            return Err("expected a single NSS or WS pin");
        };
        let (output, input) = if audio {
            let mode = spi.peek(reg::I2SCFGR).unwrap() >> 1 & 7;
            (
                matches!(mode, 0 | 2 | 4 | 5)
                    .then(|| key(r.mosi))
                    .transpose()?,
                matches!(mode, 1 | 3 | 4 | 5)
                    .then(|| key(r.miso))
                    .transpose()?,
            )
        } else if master {
            (Some(key(r.mosi)?), Some(key(r.miso)?))
        } else {
            (Some(key(r.miso)?), Some(key(r.mosi)?))
        };
        Ok(crate::mb1364::SerialPads {
            select: key(Some(*select))?,
            clock: key(r.clock)?,
            output,
            input,
            audio,
        })
    }

    pub(super) fn observe_new_spi_input(&mut self, port: usize, pin: usize) {
        use crate::spi::{bit::*, reg};
        for id in SpiId::ALL {
            let i = id.index();
            let r = &self.routes.spi[i];
            let pad = Some((port, pin));
            if pad != r.miso && pad != r.mosi && pad != r.clock {
                continue;
            }
            let s = &self.links.spi[i];
            if !s.is_audio()
                && s.peek(reg::CFG2).unwrap() & CFG2_MASTER != 0
                && !s.observing_edges()
            {
                self.observe_spi_transfer(id);
            }
        }
    }

    /// Observe the current transfer without applying an external voltage to MISO.
    pub fn observe_spi_transfer(&mut self, id: SpiId) -> Option<Tick> {
        let i = id.index();
        self.sync_due_links();
        if !self.links.spi[i].is_audio() && !self.links.spi[i].observing_edges() {
            self.observe_spi(i, true);
            if self.links.spi[i].observing_edges()
                && self.links.spi[i]
                    .next_event()
                    .is_some_and(|t| t <= self.now)
            {
                self.sync_spi_edges(i, self.now, false);
            }
            self.links.events.invalidate(1 << i);
            self.refresh_link_deadline();
            self.deadline.set(None);
        }
        self.links.spi[i].next_event()
    }

    fn observe_spi(&mut self, i: usize, probe: bool) {
        let route = &self.routes.spi[i];
        let Some((port, pin)) = route.clock else {
            return;
        };
        let peer = self
            .links
            .wire
            .as_ref()
            .and_then(|w| w.pair(&mut self.links.spi, i));
        let wired = peer.is_some();
        use crate::spi::{bit::*, reg};
        let cfg = self.links.spi[i].peek(reg::CFG2).unwrap();
        let half = cfg & CFG2_COMM_MASK == CFG2_COMM_MASK;
        let input = [route.miso, route.mosi, route.clock]
            .into_iter()
            .flatten()
            .any(|(p, n)| self.gpio[p].external_inputs()[n].is_some());
        if !(probe || wired || input) || !self.links.spi[i].observe_edges() {
            return;
        }
        let idle = cfg & (CFG2_CPOL | CFG2_SP_MASK) == CFG2_CPOL;
        if let Some((p, n)) = route.mosi {
            self.gpio[p].set_af_output(n, self.links.spi[i].initial_mosi());
            self.dirty_ports |= 1 << p;
        }
        self.gpio[port].set_af_output(pin, Some(idle));
        self.dirty_ports |= 1 << port;
        if let Some((master, slave, j)) = self
            .links
            .wire
            .as_ref()
            .and_then(|w| w.pair(&mut self.links.spi, i))
        {
            let high = cfg & CFG2_SSIOP != 0;
            slave.slave_pads_at(self.now, !high, idle, false);
            let first = master.initial_mosi();
            let reply = slave.slave_pads_at(self.now, high, idle, first.unwrap_or(false));
            if half && slave.peek(reg::CFG2).unwrap() & CFG2_COMM_MASK == CFG2_COMM_MASK {
                for (p, n) in [route.mosi, self.routes.spi[j].miso].into_iter().flatten() {
                    self.gpio[p].set_af_output(n, first.or(reply));
                    self.dirty_ports |= 1 << p;
                }
            }
        }
    }

    fn sync_spi_edges(&mut self, i: usize, now: Tick, external: bool) {
        use crate::spi::{bit::*, reg};
        let route = &self.routes.spi[i];
        let cfg = self.links.spi[i].peek(reg::CFG2).unwrap();
        let ti = cfg & CFG2_SP_MASK != 0;
        let half = cfg & CFG2_COMM_MASK == CFG2_COMM_MASK;
        let input = if half { route.mosi } else { route.miso };
        let level = input.is_none_or(|(p, n)| {
            self.gpio[p].external_inputs()[n].is_none() || self.gpio[p].pad_levels() & (1 << n) != 0
        });
        let gpio = &mut self.gpio;
        let mut dirty = 0;
        let mut drive = |pad: Option<(usize, usize)>, value| {
            if let Some((port, pin)) = pad {
                gpio[port].set_af_output(pin, value);
                dirty |= 1 << port;
            }
        };
        if let Some((master, slave, j)) = self
            .links
            .wire
            .as_ref()
            .and_then(|w| w.pair(&mut self.links.spi, i))
        {
            let other = &self.routes.spi[j];
            let shared = half && slave.peek(reg::CFG2).unwrap() & CFG2_COMM_MASK == CFG2_COMM_MASK;
            let high = master.peek(reg::CFG2).unwrap() & CFG2_SSIOP != 0;
            master.sync_timed_edges(now, |at, clock, data, pulse| {
                if ti {
                    for &pin in &self.routes.nss[i] {
                        drive(Some(pin), Some(pulse));
                    }
                }
                drive(route.clock, Some(clock));
                drive(other.clock, Some(clock));
                let reply = slave.slave_pads_at(
                    if external { self.now } else { at },
                    if ti { pulse } else { high ^ pulse },
                    clock,
                    data.unwrap_or(false),
                );
                if shared {
                    // RM0433 Fig. 613 leaves master MISO and slave MOSI available to GPIO.
                    drive(route.mosi, data.or(reply));
                    drive(other.miso, data.or(reply));
                } else {
                    drive(route.mosi, data);
                    drive(other.mosi, data);
                    drive(other.miso, reply);
                    drive(route.miso, reply);
                }
                reply.unwrap_or(false)
            });
            if slave.release_miso(self.now) {
                drive(other.miso, None);
                drive(route.miso, None);
            }
            self.links.events.invalidate(1 << j);
            self.links.dirty |= 1 << j;
        } else {
            let master = &mut self.links.spi[i];
            let port = &mut self.links.spi_ports[i];
            let peer = (!port.components().is_empty()).then_some(port);
            master.sync_probed_edges(now, peer, |_, clock, data, pulse| {
                if ti {
                    for &pin in &self.routes.nss[i] {
                        drive(Some(pin), Some(pulse));
                    }
                }
                drive(route.clock, Some(clock));
                drive(route.mosi, data);
                level
            });
        }
        self.dirty_ports |= dirty;
    }

    fn release_spi_pads(&mut self, i: usize) {
        let peer = self
            .links
            .wire
            .as_ref()
            .filter(|w| w.connected_slave() == Some(i))
            .and_then(|w| (0..6).find(|&k| w.observes(k)));
        for (p, n) in [
            self.routes.spi[i].miso,
            peer.and_then(|k| self.routes.spi[k].miso),
        ]
        .into_iter()
        .flatten()
        {
            self.gpio[p].set_af_output(n, None);
            self.dirty_ports |= 1 << p;
        }
    }
    pub(super) fn sync_spi(&mut self, i: usize) {
        let now = self.now;
        self.links.events.invalidate(1 << i);
        self.links.dirty |= 1 << i;
        if self.links.spi[i].release_miso(now) {
            self.release_spi_pads(i);
        }
        if self.links.spi[i].is_audio() {
            let data = self.routes.spi[i]
                .miso
                .is_some_and(|(p, n)| self.gpio[p].pad_levels() & (1 << n) != 0);
            self.links.spi[i].sync_audio(now, data);
        } else {
            self.transfer_spi(i, now, false);
        }
    }
    fn transfer_spi(&mut self, i: usize, now: Tick, external: bool) {
        if self.links.spi[i].observing_edges() {
            self.sync_spi_edges(i, now, external);
        } else if let Some((master, slave, j)) = self
            .links
            .wire
            .as_ref()
            .and_then(|w| w.pair(&mut self.links.spi, i))
        {
            master.sync_wired(now, slave);
            self.links.dirty |= 1 << j;
        } else {
            self.links.spi[i].sync(now, &mut self.links.spi_ports[i]);
        }
    }
    pub(super) fn sync_i2c(&mut self, i: usize) {
        let now = self.now;
        self.links.events.invalidate(1 << (6 + i));
        self.links.dirty |= 1 << (6 + i);
        if let Some(k) = i2c_line::sync(
            &mut self.links.i2c,
            i,
            now,
            &mut self.links.i2c_ports,
            self.links.i2c_wire.as_deref(),
        ) {
            self.links.dirty |= 1 << (6 + k);
            self.links.events.invalidate(1 << (6 + k));
        }
    }
    pub(super) fn sync_due_links(&mut self) {
        if self.links.deadline.is_none_or(|t| t > self.now) {
            return;
        }
        let now = self.now;
        if self
            .security
            .as_ref()
            .and_then(|s| s.due)
            .is_some_and(|t| t <= now)
        {
            self.finish_security(now);
            self.security_changed()
        }
        if self.qspi.due.is_some_and(|t| t <= now) {
            self.sync_qspi();
        }
        if let Some(a) = &mut self.links.audio {
            a.sai.sync_gpio(now, &mut self.gpio);
            if let Some(rx) = &mut a.rx {
                rx.sync(now);
            }
        }
        let mut sample_nss = false;
        let scheduled = self.links.events.scheduled_mask();
        for i in mimop_stm32_common::boundary::indices(u32::from(scheduled & 63)) {
            if self.links.spi[i].next_event().is_some_and(|t| t <= now) {
                self.sync_spi(i);
                sample_nss |= self.drive_nss(i);
            }
        }
        for i in mimop_stm32_common::boundary::indices(u32::from(scheduled >> 6)) {
            if self.links.i2c[i].next_event().is_some_and(|t| t <= now) {
                self.sync_i2c(i);
            }
        }
        self.links_dirty = true;
        self.refresh_link_deadline();
        if sample_nss {
            self.sample_ports();
        }
    }
    pub fn pdm_input(&mut self, i: usize, levels: u8) -> bool {
        if !matches!(i, 0 | 3) {
            return false;
        }
        self.links
            .audio
            .get_or_insert_with(Default::default)
            .sai
            .pdm_input(i, levels);
        true
    }
    pub(crate) fn attached_sai(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.links.audio.as_ref()?.sai.attached(id)
    }
    pub fn sai_port(
        &mut self,
        i: usize,
        j: usize,
    ) -> Option<&mut mimop::components::audio::AudioPort> {
        if i >= 4 || j >= 2 {
            return None;
        }
        Some(
            self.links
                .audio
                .get_or_insert_with(Default::default)
                .sai
                .port(i, j),
        )
    }
    // RM0433 Fig. 61. The selector is readable immediately. A stopped
    // external source must supply an edge before its replacement can run.
    pub(super) fn switch_audio_clocks(&mut self, old: [u32; 5]) {
        let mut pending = self.links.audio.as_ref().map_or(0, |a| a.waiting_ckin);
        for (i, new) in self.rcc.audio_selectors().into_iter().enumerate() {
            if new == 3 {
                pending &= !(1 << i);
            } else if old[i] == 3 {
                pending |= 1 << i;
            }
        }
        if pending != 0 || self.links.audio.is_some() {
            self.links
                .audio
                .get_or_insert_with(Default::default)
                .waiting_ckin = pending;
        }
    }

    fn resume_audio_clocks(&mut self) -> bool {
        let Some(a) = &mut self.links.audio else {
            return false;
        };
        let waiting = a.waiting_ckin;
        if waiting == 0 {
            return false;
        }
        for (i, sel) in self.rcc.audio_selectors().into_iter().enumerate() {
            if waiting & (1 << i) != 0
                && self
                    .rcc
                    .audio_source(sel)
                    .is_ok_and(|(n, d)| n != 0 && d != 0)
            {
                a.waiting_ckin &= !(1 << i);
            }
        }
        if waiting == a.waiting_ckin {
            return false;
        }
        self.bind_links();
        true
    }

    fn bind_sai(&mut self) {
        use crate::rcc::registers::{APB2ENR, APB4ENR};
        let Some(a) = &mut self.links.audio else {
            return;
        };
        for i in 0..4 {
            let gate = if i == 3 {
                (APB4ENR, 21)
            } else {
                (APB2ENR, 22 + i as u32)
            };
            if self.rcc.link_reset(gate) {
                a.sai.reset(i, &mut self.gpio);
                continue;
            }
            let enabled = self.rcc.link_enabled(gate);
            a.sai.gate(i, enabled);
            if enabled {
                for j in 0..2 {
                    let ratio = if a.waiting_ckin & (1 << Rcc::sai_mux(i, j)) != 0 {
                        (0, 0)
                    } else {
                        self.rcc.sai_ratio(i, j).unwrap_or_default()
                    };
                    a.sai.kernel(i, j, ratio, true, self.now);
                }
            }
        }
    }
    pub(super) fn access_sai(&mut self, i: usize, off: u32, lanes: u32, v: Option<u32>) -> u32 {
        self.links.audio.get_or_insert_with(Default::default);
        self.bind_sai();
        let a = &mut self.links.audio.as_mut().unwrap().sai;
        let result = if let Some(v) = v {
            let error = if matches!(off, 4 | 36)
                && v & lanes & 65536 != 0
                && self.rcc.sai_ratio(i, usize::from(off == 36)).is_err()
            {
                Some("reserved SAI kernel clock")
            } else {
                let err = a.write(i, off, v, lanes, self.now).err();
                if err.is_none() && matches!(off, 4 | 36) {
                    a.route(
                        i,
                        usize::from(off == 36),
                        &mut self.gpio,
                        crate::pin_functions::SIGNALS,
                        self.now,
                    );
                }
                err
            };
            if let Some(e) = error {
                self.attention
                    .set_unsupported_if_absent(|| format!("unsupported STM32H743 {e}"));
            }
            0
        } else {
            a.read(i, off)
        };
        self.links_dirty = true;
        self.refresh_link_deadline();
        self.deadline.set(None);
        result
    }
    pub(super) fn sai_dma(&self, i: usize, j: usize, tx: bool) -> bool {
        self.links
            .audio
            .as_ref()
            .is_some_and(|a| a.sai.dma(i, j, tx))
    }
    pub(super) fn sai_irq(&self, irq: usize) -> bool {
        self.links.audio.as_ref().is_some_and(|a| {
            SAI_IRQ
                .iter()
                .position(|n| *n == irq)
                .is_some_and(|i| a.sai.irq(i))
        })
    }
    pub(super) fn spdif(&self) -> Option<&Receiver> {
        if self.rcc.link_enabled(SPDIF_GATE) {
            self.links.audio.as_ref()?.rx.as_ref()
        } else {
            None
        }
    }
    pub(super) fn spdif_irq(&self) -> bool {
        self.spdif().is_some_and(Receiver::irq)
    }
    pub(super) fn access_spdif(&mut self, o: u32, lanes: u32, value: Option<u32>) -> u32 {
        if !self.rcc.link_enabled(SPDIF_GATE) {
            return 0;
        }
        let rx = self
            .links
            .audio
            .get_or_insert_with(Default::default)
            .rx
            .get_or_insert_with(Default::default);
        self.links_dirty = true;
        if let Some(v) = value {
            if let Err(e) = rx.write(o, v, lanes) {
                self.attention
                    .set_unsupported_if_absent(|| format!("unsupported STM32H743 {e}"));
            }
            rx.kernel(self.now, self.rcc.spdif_ratio());
            self.refresh_link_deadline();
            self.deadline.set(None);
            0
        } else {
            rx.read(o)
        }
    }
    // Count only PC9 edges. A stalled external source has no CPU deadline.
    fn spi_ckin_cycle(&mut self, i: usize) -> bool {
        use crate::spi::{bit::*, reg};
        let spi = &mut self.links.spi[i];
        if spi.peek(reg::CR1).unwrap() & CR1_CSTART == 0
            || spi.peek(reg::CFG2).unwrap() & CFG2_MASTER == 0
        {
            return false;
        }
        let count = &mut self
            .links
            .audio
            .get_or_insert_with(Default::default)
            .spi_cycles[i];
        let previous = Tick(*count);
        *count = count.saturating_add(1);
        let now = Tick(*count);
        spi.set_kernel_ratio(1, 1, previous);
        spi.set_clock_enabled(true, previous);
        self.observe_spi(i, false);
        self.transfer_spi(i, now, true);
        self.links.spi[i].set_clock_enabled(false, now);
        self.links.events.invalidate(1 << i);
        self.links.dirty |= 1 << i;
        self.drive_nss(i);
        true
    }
    pub(super) fn audio_pad(&mut self, port: usize, pin: usize) {
        if (port, pin) == (2, 9)
            && mimop_stm32_common::pin_functions::clock_input(
                crate::pin_functions::SIGNALS,
                &self.gpio,
                41,
                "I2S_CKIN",
            )
        {
            let mut changed = self.resume_audio_clocks();
            if let Some(a) = &mut self.links.audio {
                for i in 0..4 {
                    changed |= a.sai.kernel_cycle(i, &mut self.gpio, self.now);
                }
            }
            // Settle prior holds before a master can start another one on this edge.
            for id in SpiId::ALL.into_iter().take(3) {
                if self.rcc.spi_ckin(id) && self.links.spi[id.index()].clock_miso_release() {
                    self.release_spi_pads(id.index());
                    changed = true;
                }
            }
            for id in SpiId::ALL.into_iter().take(3) {
                if !self.rcc.spi_ckin(id) {
                    continue;
                }
                let i = id.index();
                if !self.links.spi[i].is_audio() {
                    changed |= self.spi_ckin_cycle(i);
                    continue;
                }
                let data = self.routes.spi[i]
                    .miso
                    .is_some_and(|(p, n)| self.gpio[p].pad_levels() & (1 << n) != 0);
                if self.links.spi[i].audio_ckin(self.now, data) {
                    self.drive_audio(i);
                    self.links.dirty |= 1 << i;
                    changed = true;
                }
            }
            if changed {
                self.links_dirty = true;
                self.deadline.set(None);
                self.service_dma();
            }
        }
        if let Some(a) = &mut self.links.audio
            && a.sai.external(port * 16 + pin, &mut self.gpio, self.now)
        {
            self.links_dirty = true;
            self.deadline.set(None);
            self.service_dma();
        }
        use crate::gpio::reg::{AFRH, AFRL, MODER};
        let input = match (port, pin) {
            (3, 7) => 0,
            (3, 8) => 1,
            (2, 4) => 2,
            (2, 5) => 3,
            _ => return,
        };
        let gpio = &self.gpio[port];
        if gpio.config(MODER) >> (2 * pin) & 3 != 2
            || gpio.config(if pin < 8 { AFRL } else { AFRH }) >> (4 * (pin % 8)) & 15 != 9
        {
            return;
        }
        if let Some(rx) = self.links.audio.as_mut().and_then(|a| a.rx.as_mut()) {
            rx.transition(input, gpio.pad_levels() & (1 << pin) != 0, self.now);
            self.route_signals();
            self.links_dirty = true;
            self.refresh_link_deadline();
            self.deadline.set(None);
            self.service_dma();
        }
    }
    /// Feed a recovered unit interval measured in SPDIFRX kernel clocks.
    pub fn spdif_symbol(&mut self, input: u8, level: bool, clocks: u16) {
        if self.rcc.link_enabled(SPDIF_GATE)
            && self.rcc.spdif_ratio().1 != 0
            && let Some(rx) = self.links.audio.as_mut().and_then(|a| a.rx.as_mut())
        {
            rx.symbol(input, level, clocks);
            self.route_signals();
            self.links_dirty = true;
            self.service_dma();
        }
    }
    pub(super) fn bind_links(&mut self) {
        if let Some(audio) = &mut self.links.audio {
            if self.rcc.link_reset(SPDIF_GATE) {
                audio.rx = None;
            } else if let Some(rx) = &mut audio.rx {
                rx.kernel(
                    self.now,
                    if self.rcc.link_enabled(SPDIF_GATE) {
                        self.rcc.spdif_ratio()
                    } else {
                        (0, 0)
                    },
                );
            }
            self.bind_sai();
        }

        self.links_dirty = true;
        for id in SpiId::ALL {
            let spi = &mut self.links.spi[id.index()];
            if self.rcc.link_reset(id.gate()) {
                spi.reset();
            }
            let ratio = self.rcc.spi_ratio(id).unwrap_or_else(|reason| {
                self.attention.set_unsupported_if_absent(|| {
                    format!("unsupported STM32H743 {} {reason}", id.name())
                });
                None
            });
            let ratio = ratio.filter(|_| {
                id.index() >= 3
                    || self
                        .links
                        .audio
                        .as_ref()
                        .is_none_or(|a| a.waiting_ckin & 1 == 0)
            });
            if let Some((n, d)) = ratio {
                spi.switch_kernel_ratio(n, d, self.now);
            }
            spi.set_clock_enabled(ratio.is_some(), self.now);
            if self.rcc.spi_ckin(id) && !spi.is_audio() {
                spi.switch_kernel_ratio(1, 1, self.now);
            }
        }
        for id in I2cId::ALL {
            let i2c = &mut self.links.i2c[id.index()];
            if self.rcc.link_reset(id.gate()) {
                i2c.reset();
            }
            let ratio = self.rcc.i2c_ticks(id);
            if let Some((n, d)) = ratio {
                i2c.set_kernel_ratio(n, d);
            }
            i2c.set_clock_enabled(ratio.is_some(), self.now);
        }
        self.rebuild_link_events();
    }
    pub(crate) fn sample_links(&mut self, nvic: &mut Nvic) {
        if !std::mem::take(&mut self.links_dirty) {
            return;
        }

        if self
            .security
            .as_mut()
            .is_some_and(|s| std::mem::take(&mut s.lines_dirty))
        {
            nvic.set_optional_line(self.security_line(79));
            nvic.set_line(80, self.security_line(80))
        }
        if std::mem::take(&mut self.qspi.lines_dirty) {
            nvic.set_line(92, self.qspi.line());
        }
        if std::mem::take(&mut self.can.lines_dirty) {
            for irq in fdcan::IRQS {
                nvic.set_line(irq, self.can.line(irq));
            }
        }
        nvic.set_line(97, self.spdif_irq());
        if let Some(a) = &self.links.audio {
            for (i, irq) in SAI_IRQ.into_iter().enumerate() {
                nvic.set_line(irq, a.sai.irq(i));
            }
        }
        let dirty = std::mem::take(&mut self.links.dirty);
        for i in mimop_stm32_common::boundary::indices(dirty.into()) {
            if i < 6 {
                let id = SpiId::ALL[i];
                nvic.set_line(
                    id.irq(),
                    self.rcc.link_enabled(id.gate()) && self.links.spi[id.index()].irq_line(),
                );
                continue;
            }
            let id = I2cId::ALL[i - 6];
            let i2c = &self.links.i2c[id.index()];
            let enabled = self.rcc.link_enabled(id.gate());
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
        let now = self.now;
        if value.is_none() && off != crate::spi::reg::RXDR {
            return self.links.spi[id.index()].peek(off).unwrap_or(0);
        }
        // HAL sends CSTART with each word. Reasserting it during an active
        // transfer leaves the shifter, pads and deadline unchanged.
        if off == crate::spi::reg::CR1
            && lanes == u32::MAX
            && let Some(v) = value
            && v & crate::spi::bit::CR1_CSTART != 0
        {
            let spi = &self.links.spi[id.index()];
            if spi.peek(off) == Some(v) && !spi.is_audio() && spi.next_event().is_some() {
                return 0;
            }
        }
        if lanes != u32::MAX
            && matches!(
                (off, value),
                (crate::spi::reg::TXDR, Some(_)) | (crate::spi::reg::RXDR, None)
            )
            && lanes.count_ones() < u32::from(self.links.spi[id.index()].bits())
        {
            let register = if value.is_some() { "TXDR" } else { "RXDR" };
            self.attention.set_unsupported(format!(
                "unsupported STM32H743 {} {register} access narrower than data size",
                id.name()
            ));
            return 0;
        }
        self.links_dirty = true;
        self.deadline.set(None);
        self.links.events.invalidate(1 << id.index());
        self.links.dirty |= 1 << id.index();
        let spi = &mut self.links.spi[id.index()];
        let result = if let Some(v) = value {
            use crate::spi::{
                bit::{CFG2_COMM_MASK, CR1_CSTART, CR1_HDDIR, CR1_SPE},
                reg::{CFG2, CR1},
            };
            if off == CR1
                && v & lanes & CR1_CSTART != 0
                && spi.software_suspended()
                && (v | !lanes) & CR1_SPE != 0
            {
                self.attention.set_unsupported(format!(
                    "unsupported STM32H743 {} CSTART before disable after CSUSP",
                    id.name()
                ));
                return 0;
            }
            // RM0433 §50.4.6 requires a disabled peripheral for a direction change.
            if off == CR1 && lanes & CR1_HDDIR != 0 && !spi.is_audio() {
                let old = spi.peek(CR1).unwrap();
                if (old ^ v) & CR1_HDDIR != 0
                    && old & (v | !lanes) & CR1_SPE != 0
                    && spi.peek(CFG2).unwrap() & CFG2_COMM_MASK == CFG2_COMM_MASK
                {
                    self.attention.set_unsupported(format!(
                        "unsupported STM32H743 {} HDDIR change while enabled",
                        id.name()
                    ));
                    return 0;
                }
            }
            spi.write(off, v, lanes, now);
            if off != crate::spi::reg::TXDR
                && let Some(reason) = spi.unsupported()
            {
                self.attention
                    .set_unsupported(format!("unsupported STM32H743 {} {reason}", id.name()));
            }
            0
        } else {
            spi.read_lanes(off, lanes, now)
        };
        if value.is_some() && self.routes.spi[id.index()].clock.is_some() {
            let i = id.index();
            let route = &self.routes.spi[i];
            if off == crate::spi::reg::CR1 && spi.peek(off).unwrap() & crate::spi::bit::CR1_SPE == 0
            {
                let cfg = spi.peek(crate::spi::reg::CFG2).unwrap();
                let data = if spi.is_audio() || cfg & crate::spi::bit::CFG2_MASTER != 0 {
                    route.mosi
                } else {
                    route.miso
                };
                for (p, n) in [route.clock, data].into_iter().flatten() {
                    self.gpio[p].set_af_output(n, None);
                    self.dirty_ports |= 1 << p;
                }
            }
            self.observe_spi(i, false);
        }
        self.refresh_link_deadline();
        if value.is_some()
            && matches!(
                off,
                crate::spi::reg::CR1 | crate::spi::reg::CFG2 | crate::spi::reg::I2SCFGR
            )
            && (self.drive_nss(id.index()) || self.routes.spi[id.index()].clock.is_some())
        {
            if let Some((port, _)) = self.routes.spi[id.index()].clock {
                self.dirty_ports |= 1 << port;
            }
            self.sample_ports();
        }
        result
    }
    pub(super) fn access_i2c(
        &mut self,
        id: I2cId,
        off: u32,
        lanes: u32,
        value: Option<u32>,
    ) -> u32 {
        let now = self.now;
        if value.is_none() && off == crate::i2c::reg::ISR {
            return self.links.i2c[id.index()].isr();
        }
        if value.is_none() && off == crate::i2c::reg::RXDR && lanes & 0xff == 0 {
            return 0;
        }
        let changes = value.is_some() || off == crate::i2c::reg::RXDR;
        if changes {
            self.links_dirty = true;
            self.deadline.set(None);
        }
        let i2c = &mut self.links.i2c[id.index()];
        let result = if let Some(v) = value {
            i2c.write(off, v, lanes, now);
            if let Some(reason) = i2c.unsupported() {
                self.attention
                    .set_unsupported(format!("unsupported STM32H743 {} {reason}", id.name()));
            }
            0
        } else {
            i2c.read(off, now)
        };
        if changes {
            self.links.events.invalidate(1 << (6 + id.index()));
            self.links.dirty |= 1 << (6 + id.index());
            self.refresh_link_deadline();
        }
        result
    }
    pub(super) fn validate_links(&self) -> Result<(), StateError> {
        let waiting = self.links.audio.as_ref().map_or(0, |a| a.waiting_ckin);
        if waiting & !31 != 0
            || self
                .rcc
                .audio_selectors()
                .into_iter()
                .enumerate()
                .any(|(i, s)| s == 3 && waiting & (1 << i) != 0)
        {
            return Err(StateError::InvalidState("I2S_CKIN clock switch".into()));
        }
        if self
            .links
            .audio
            .as_ref()
            .is_some_and(|a| !a.sai.valid(4) || a.rx.as_ref().is_some_and(|r| !r.valid()))
        {
            return Err(StateError::InvalidState("SPDIFRX".into()));
        }
        for id in SpiId::ALL {
            let i = id.index();
            self.links.spi[i].validate_restored()?;
            self.links.spi_ports[i].validate_restored()?;
            if self.links.spi[i].instance() != id
                || self.links.spi_ports[i]
                    .components()
                    .iter()
                    .any(|d| match d.cs {
                        None => !d.selected,
                        Some(key) => {
                            usize::from(key) >= self.gpio.len() * 16
                                || d.selected
                                    == (self.gpio[key as usize / 16].cs_levels()
                                        & (1 << (key % 16))
                                        != 0)
                        }
                    })
            {
                return Err(StateError::InvalidState("STM32H743 SPI attachment".into()));
            }
        }
        for id in I2cId::ALL {
            let i = id.index();
            self.links.i2c[i].validate_restored()?;
            self.links.i2c_ports[i].validate_restored()?;
        }
        if self.links.earliest_phase().is_some_and(|t| t <= self.now)
            || SpiId::ALL.into_iter().any(|id| {
                self.links.spi[id.index()].kernel_ratio()
                    != self
                        .rcc
                        .spi_ratio(id)
                        .ok()
                        .flatten()
                        .filter(|_| id.index() >= 3 || waiting & 1 == 0)
            })
            || I2cId::ALL
                .into_iter()
                .any(|id| self.links.i2c[id.index()].kernel_ratio() != self.rcc.i2c_ticks(id))
        {
            return Err(StateError::InvalidState("STM32H743 SPI/I2C clock".into()));
        }
        Ok(())
    }
}

#[test]
fn reject_mismatched_links() {
    let mut b = Stm32h743Bus::new(None, false);
    b.links.spi.swap(0, 1);
    assert!(b.validate_links().is_err());
    b.links.spi.swap(0, 1);
    b.links.i2c[0].set_clock_enabled(true, Tick(0));
    assert!(b.validate_links().is_err());
    b.links.i2c[0].set_clock_enabled(false, Tick(0));
    b.links.spi_ports[5].attach(SpiComponent::Loopback, Some(176));
    assert!(b.validate_links().is_err());
}

#[test]
fn restored_bus_errors_drive_only_er() {
    use crate::i2c::{bit::*, reg};
    let mut b = Stm32h743Bus::new(None, false);
    let mut nvic = Nvic::new();
    for id in I2cId::ALL {
        let (en, bit) = id.gate();
        b.write32(&(), m::RCC_BASE + en, 1 << bit).unwrap();
        b.write32(&(), id.base(), CR1_PE | CR1_ERRIE).unwrap();
        // The single-master peer cannot induce BERR. A saved controller can
        // carry it, so exercise the level, NVIC routing and ICR clear together.
        let i2c = &mut b.links.i2c[id.index()];
        let mut state = serde_json::to_value(&*i2c).unwrap();
        state["isr"] = (ISR_TXE | ISR_BERR).into();
        *i2c = serde_json::from_value(state).unwrap();
        b.validate_links().unwrap();
        b.rebuild_links();
        b.sample_links(&mut nvic);
        assert!(b.irq_line(id.er_irq()));
        assert!(nvic.is_pending(id.er_irq()));
        assert!(!nvic.line_level(id.ev_irq()));
        b.write32(&(), id.base() + reg::ICR, ISR_BERR).unwrap();
        b.sample_links(&mut nvic);
        assert!(!nvic.line_level(id.er_irq()));
    }
}

use mimop_stm32_common::ip::i2c_line;

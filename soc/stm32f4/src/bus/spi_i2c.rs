//! Instance connections bypass AF routing. Both modes use active-low GPIO CS.
use super::*;
use mimop_stm32_common::ip::spdifrx::Receiver;
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
struct Audio {
    pair: Option<(SpiId, SpiId)>,
    #[serde(skip)]
    clocks_connected: bool,
    rx: Option<Receiver>,
    sai: mimop_stm32_common::ip::sai::Fabric,
}

use crate::{
    dma_map::SerialRequest,
    gpio::{Pad, pad_key},
    i2c::{I2c, I2cComponent, I2cId, I2cPort, I2cRoute},
    spi::{Spi, SpiComponent, SpiId, SpiLinks, SpiPads, SpiPort, SpiRoute},
};
use mimop::components::bus_wiring::RouteError;
use mimop::state::{RestoreState, StateError};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SerialPorts {
    pub(super) spi: [Spi; 5],
    audio: Option<Box<Audio>>,
    pub(super) extensions: [Option<Box<Spi>>; 2],
    pub(super) i2c: [I2c; 3],
    #[serde(skip)]
    dma_enabled: u8,
    #[serde(skip)]
    pub(super) deadlines: Deadlines<9>,
    #[serde(skip)]
    levels: u16,
    #[serde(skip)]
    changed: u16,
    #[serde(skip)]
    has_routes: bool,
    i2c_wire: Option<Box<i2c_line::Wire>>,
    wire: Option<Box<mimop_stm32_common::ip::spi_cs::Wire>>,
    spi_ports: [SpiPort; 5],
    i2c_ports: [I2cPort; 3],
    #[serde(skip)]
    pub(super) cs: [u16; 6],
}

impl SerialPorts {
    pub(super) fn new<C: F4Chip>() -> Self {
        Self {
            audio: None,
            extensions: Default::default(),
            spi: SpiId::ALL.map(|id| Spi::with_instance(C::spi_capabilities(id))),
            i2c: I2cId::ALL.map(|_| I2c::new(true)),
            dma_enabled: 0,
            deadlines: Default::default(),
            levels: 0,
            changed: 0,
            has_routes: false,
            wire: None,
            i2c_wire: None,
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
            cs: [0; 6],
        }
    }
    pub(super) fn valid_instances<C: F4Chip>(&self) -> bool {
        self.audio
            .as_ref()
            .and_then(|a| a.rx.as_ref())
            .is_none_or(|r| C::SPI.len() == 4 && r.valid())
            && self
                .audio
                .as_ref()
                .and_then(|a| a.pair)
                .is_none_or(|(m, s)| {
                    m != s
                        && C::spi_capabilities(m).i2s
                        && C::spi_capabilities(s).i2s
                        && C::SPI.contains(&m)
                        && C::SPI.contains(&s)
                })
            && (C::SPI.len() == 5 || self.extensions.iter().all(Option::is_none))
            && self.extensions.iter().enumerate().all(|(n, ext)| {
                let i = n + 1;
                let route = self.spi[i].attached_audio().map_or(&[][..], |p| p.route());
                let secondary = ext
                    .as_ref()
                    .and_then(|s| s.attached_audio())
                    .map_or(&[][..], |p| p.route());
                match duplex_route::<C>(i, route) {
                    Ok(true) => secondary == route,
                    Ok(false) => secondary.is_empty(),
                    Err(_) => false,
                }
            })
            && SpiId::ALL
                .into_iter()
                .all(|id| C::SPI.contains(&id) || self.spi_ports[id.index()].is_empty())
    }
    pub(super) fn inherit(&mut self, old: &mut Self) {
        self.audio = old.audio.take();
        if let Some(a) = &mut self.audio {
            a.rx = None;
            a.sai.reset_all();
        }
        for (new, old) in self.spi.iter_mut().zip(&mut old.spi) {
            new.inherit_audio(old);
        }
        for (new, previous) in self.extensions.iter_mut().zip(old.extensions.iter_mut()) {
            if let Some(ext) = previous
                && ext.attached_audio().is_some()
            {
                new.get_or_insert_with(|| Box::new(Spi::new()))
                    .inherit_audio(ext);
            }
        }
        self.wire = old.wire.take();
        self.i2c_wire = old.i2c_wire.take();
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
        self.cs = old.cs;
        self.has_routes = old.has_routes;
    }
    fn clock_peer(&self, i: usize) -> Option<SpiId> {
        let audio = self.audio.as_ref()?;
        let (main, peer) = audio.pair?;
        (main.index() == i && audio.clocks_connected).then_some(peer)
    }
    fn update(&mut self, index: usize, enabled: bool) {
        let (due, shift, mask, level) = if index < self.spi.len() {
            let ip = &self.spi[index];
            (
                ip.next_event(),
                index,
                1,
                u16::from(
                    enabled
                        && (ip.irq_line()
                            || self
                                .extensions
                                .get(index.wrapping_sub(1))
                                .and_then(Option::as_ref)
                                .is_some_and(|ext| ext.irq_line())),
                ),
            )
        } else {
            let i = index - self.spi.len();
            let ip = &self.i2c[i];
            self.dma_enabled = (self.dma_enabled & !(1 << i)) | (u8::from(ip.dma_enabled()) << i);
            let level = if enabled {
                u16::from(ip.ev_irq_line()) | (u16::from(ip.er_irq_line()) << 1)
            } else {
                0
            };
            (ip.next_event(), self.spi.len() + 2 * i, 3, level)
        };
        let next = (self.levels & !(mask << shift)) | (level << shift);
        self.changed |= self.levels ^ next;
        self.levels = next;
        self.deadlines.update(index, due);
    }

    fn update_sai(&mut self) {
        if let Some(a) = &self.audio {
            self.deadlines.update(
                8,
                a.sai
                    .next_event()
                    .into_iter()
                    .chain(a.rx.as_ref().and_then(Receiver::next_event))
                    .min(),
            );
            let old = self.levels;
            self.levels =
                old & !(3 << 12) | u16::from(a.sai.irq(0)) << 12 | u16::from(a.sai.irq(1)) << 13;
            self.changed |= self.levels ^ old;
        }
    }
    pub(super) fn sync(&mut self, now: Tick, gates: u64, gpio: &mut [GpioPort]) -> bool {
        if self.deadlines.next().is_none_or(|d| d > now) {
            return false;
        }
        if self.deadlines.at(8).is_some_and(|t| t <= now)
            && let Some(a) = &mut self.audio
        {
            a.sai.sync_gpio(now, gpio);
            if let Some(rx) = &mut a.rx
                && rx.next_event().is_some_and(|t| t <= now)
            {
                rx.sync(now);
                if rx.irq() {
                    self.levels |= 1 << 11;
                    self.changed |= 1 << 11;
                }
            }
            self.update_sai();
        }
        let scheduled = self.deadlines.scheduled_mask() & 0xff;
        for i in mimop_stm32_common::boundary::indices(scheduled.into()) {
            if self.deadlines.at(i).is_some_and(|d| d <= now) {
                if i < self.spi.len() {
                    if let Some(s) = self.clock_peer(i)
                        && self.spi[i].i2s_selected()
                    {
                        let [main, secondary] = self.spi.get_disjoint_mut([i, s.index()]).unwrap();
                        main.sync_extension(now, secondary);
                        secondary.drive_i2s(gpio);
                        self.update(s.index(), gates & (1 << s.peripheral_id() as usize) != 0);
                    } else if self.spi[i].i2s_selected()
                        && let Some(Some(ext)) = self.extensions.get_mut(i.wrapping_sub(1))
                    {
                        self.spi[i].sync_extension(now, ext);
                        ext.drive_i2s(gpio);
                    } else if let Some((master, slave, j)) =
                        self.wire.as_ref().and_then(|w| w.pair(&mut self.spi, i))
                    {
                        master.sync_wired(now, slave);
                        self.update(j, true);
                    } else {
                        self.spi[i].sync(now, &mut self.spi_ports[i]);
                    }
                    self.spi[i].drive_spi(gpio);
                    self.spi[i].drive_i2s(gpio);
                } else {
                    let j = i - self.spi.len();
                    if let Some(k) = i2c_line::sync(
                        &mut self.i2c,
                        j,
                        now,
                        &mut self.i2c_ports,
                        self.i2c_wire.as_deref(),
                    ) {
                        self.update(5 + k, true);
                    }
                }
                let id = if i < self.spi.len() {
                    SpiId::ALL[i].peripheral_id()
                } else {
                    I2cId::ALL[i - self.spi.len()].peripheral_id()
                };
                self.update(i, gates & (1 << id as u32) != 0);
            }
        }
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
fn duplex_route<C: F4Chip>(
    i: usize,
    route: &[(mimop::bus_component::BusSignal, u16)],
) -> Result<bool, &'static str> {
    use mimop::bus_component::BusSignal::{Sdin, Sdout};
    use mimop_stm32_common::pin_functions::{i2s_af, i2s_ext_af};
    let mut main = 0;
    let mut extra = 0;
    for &(signal, key) in route {
        if matches!(signal, Sdin | Sdout) {
            let id = i as u8 + 1;
            if i2s_ext_af(C::PIN_SIGNALS, key, signal, id).is_some() {
                extra += 1;
            } else if i2s_af(C::PIN_SIGNALS, key, signal, id).is_some() {
                main += 1;
            } else {
                return Err("invalid I2S data pad");
            }
        }
    }
    match (main, extra) {
        (0, 0) if route.is_empty() => Ok(false),
        (1, 0) => Ok(false),
        (1, 1) => Ok(true),
        _ => Err("I2S needs one primary SD and optionally one opposite extension SD"),
    }
}

impl RestoreState for SerialPorts {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.audio.as_ref().is_some_and(|a| !a.sai.valid(2)) {
            return Err(StateError::InvalidState("SAI".into()));
        }
        for spi in self
            .spi
            .iter()
            .chain(self.extensions.iter().filter_map(Option::as_deref))
        {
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
        self.has_routes = self.i2c_wire.is_some()
            || self.wire.is_some()
            || self.spi_ports.iter().any(SpiPort::has_routes)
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
    }
}
impl<C: F4Chip> Stm32f4Bus<C> {
    pub fn set_i2c_smba(&mut self, id: I2cId, low: bool) {
        let i = id.index();
        self.ports.i2c[i].smba(low);
        self.ports.update(5 + i, true);
        self.invalidate_ports();
    }
    pub fn i2c_smba_low(&self, id: I2cId) -> bool {
        self.ports.i2c[id.index()].drives_smba()
    }
    pub fn wire_i2c(
        &mut self,
        master: (u8, [u16; 2]),
        slave: (u8, [u16; 2]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.ports.i2c_wire = Some(i2c_line::Wire::new(master, slave, self.ports.i2c.len())?);
        self.ports.has_routes = true;
        self.refresh_links();
        Ok(())
    }
    pub fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
        hz: u64,
    ) -> Result<(), mimop::board_io::InputError> {
        let now = self.now;
        let i = i2c_line::submit(&mut self.ports.i2c, x, now, hz)?;
        self.ports
            .deadlines
            .update(5 + i, self.ports.i2c[i].next_event());
        self.bump_boundary_generation();
        self.invalidate_ports();
        Ok(())
    }
    pub fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        i2c_line::result(&mut self.ports.i2c)
    }
    pub(crate) fn audio_pair(&self) -> Option<(SpiId, SpiId)> {
        self.ports.audio.as_ref()?.pair
    }
    /// Join CK and WS without coupling the two independent SD streams.
    pub fn wire_i2s(
        &mut self,
        main: SpiId,
        secondary: SpiId,
    ) -> Result<(), mimop::board_io::InputError> {
        if main == secondary
            || [main, secondary]
                .into_iter()
                .any(|id| !C::SPI.contains(&id) || !C::spi_capabilities(id).i2s)
        {
            return Err(mimop::board_io::InputError::InvalidArgument(
                "I2S pair".into(),
            ));
        }
        self.ports.audio.get_or_insert_with(Default::default).pair = Some((main, secondary));
        self.refresh_pair_clocks();
        Ok(())
    }
    pub fn wire_spi(
        &mut self,
        master: (u8, [u16; 3]),
        slave: (u8, [u16; 3]),
    ) -> Result<(), mimop::board_io::InputError> {
        self.ports.wire = Some(mimop_stm32_common::ip::spi_cs::Wire::new(
            master,
            slave,
            C::SPI.len(),
        )?);
        self.ports.has_routes = true;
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
            &mut self.ports.spi[..C::SPI.len()],
            self.ports.wire.as_deref(),
            x,
            now,
            hz,
            |spi| (spi.bits(), &mut spi.external),
        )?;
        self.ports
            .deadlines
            .update(i, self.ports.spi[i].next_event());
        self.bump_boundary_generation();
        self.invalidate_ports();
        Ok(())
    }
    pub fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        mimop_stm32_common::ip::spi::External::take_next(
            self.ports.spi.iter_mut().map(|spi| &mut spi.external),
        )
    }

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
    pub fn extension_audio_port(
        &mut self,
        id: SpiId,
    ) -> Option<&mut mimop::components::audio::AudioPort> {
        self.ports
            .extensions
            .get_mut(id.index().wrapping_sub(1))?
            .as_mut()?
            .audio_port()
    }
    pub fn i2s_input(&mut self, id: SpiId, ck: bool, ws: bool, sd: bool) -> Option<bool> {
        if let Some(peer) = self.ports.clock_peer(id.index()) {
            let secondary = &mut self.ports.spi[peer.index()];
            secondary.i2s_shared_clock(ck, ws, self.now);
            secondary.drive_i2s(&mut self.gpio);
            self.ports
                .update(peer.index(), self.enabled(Target::Spi(peer.index(), 0)));
        }
        if let Some(Some(ext)) = self.ports.extensions.get_mut(id.index().wrapping_sub(1)) {
            ext.i2s_shared_clock(ck, ws, self.now);
            ext.drive_i2s(&mut self.gpio);
        }
        let output = self.ports.spi[id.index()].i2s_input(ck, ws, sd, self.now);
        self.ports.update(id.index(), true);
        self.bump_boundary_generation();
        self.invalidate_ports();
        self.service_dma();
        output
    }
    pub(crate) fn attached_audio(&self, id: SpiId) -> Option<&mimop::components::audio::AudioPort> {
        self.ports.spi[id.index()].attached_audio()
    }
    pub(crate) fn attach_audio(
        &mut self,
        id: SpiId,
        route: Vec<(mimop::bus_component::BusSignal, u16)>,
    ) -> Result<(), String> {
        let s = &mut self.ports.spi[id.index()];
        if duplex_route::<C>(id.index(), &route)? {
            let slot = &mut self.ports.extensions[id.index() - 1];
            let ext = slot.get_or_insert_with(|| Box::new(Spi::new()));
            s.attach_duplex(ext, route)?;
            ext.route_extension(id.index(), &mut self.gpio, C::PIN_SIGNALS);
        } else {
            s.attach_audio(route)?;
        }
        s.route_i2s(id.index(), &mut self.gpio, C::PIN_SIGNALS);
        Ok(())
    }
    pub fn audio_port(&mut self, id: SpiId) -> Option<&mut mimop::components::audio::AudioPort> {
        self.ports.spi[id.index()].audio_port()
    }
    pub(super) fn spi_external(&mut self, key: usize) {
        let t = self.now;
        if matches!(key, 2 | 41)
            && mimop_stm32_common::pin_functions::clock_input(
                C::PIN_SIGNALS,
                &self.gpio,
                key,
                "I2S_CKIN",
            )
        {
            let mut changed = self
                .ports
                .audio
                .as_mut()
                .is_some_and(|a| a.sai.kernel_cycle(0, &mut self.gpio, t));
            for &id in C::SPI {
                let i = id.index();
                let advanced = if let Some(slave) = self.ports.clock_peer(i) {
                    let [main, secondary] =
                        self.ports.spi.get_disjoint_mut([i, slave.index()]).unwrap();
                    let advanced = main.i2s_ckin(t, Some(secondary));
                    if advanced {
                        secondary.drive_i2s(&mut self.gpio);
                        self.ports.update(slave.index(), true);
                    }
                    advanced
                } else {
                    let mut ext = self
                        .ports
                        .extensions
                        .get_mut(i.wrapping_sub(1))
                        .and_then(Option::as_deref_mut);
                    let advanced = self.ports.spi[i].i2s_ckin(t, ext.as_deref_mut());
                    if advanced && let Some(ext) = ext {
                        ext.drive_i2s(&mut self.gpio);
                    }
                    advanced
                };
                if advanced {
                    self.ports.spi[i].drive_i2s(&mut self.gpio);
                    self.ports.update(i, true);
                    changed = true;
                }
            }
            if changed {
                self.invalidate_ports();
                self.service_dma();
            }
            return;
        }
        for (i, spi) in self.ports.spi.iter_mut().enumerate() {
            if spi.i2s_selected() {
                spi.refresh_sd(i, &self.gpio, C::PIN_SIGNALS, key, false);
            }
        }
        for (n, ext) in self.ports.extensions.iter_mut().enumerate() {
            if let Some(ext) = ext {
                ext.refresh_sd(n + 1, &self.gpio, C::PIN_SIGNALS, key, true);
            }
        }
        if let Some(i) = mimop_stm32_common::ip::spi::sample_external(
            &mut self.ports.spi,
            &mut self.gpio,
            C::PIN_SIGNALS,
            key,
            t,
        ) {
            self.ports.update(i, true);
            self.invalidate_ports();
            self.service_dma();
        }
    }
    /// Observe the active master transfer without driving MISO.
    pub fn observe_spi_transfer(&mut self, id: SpiId) -> Option<Tick> {
        assert!(C::SPI.contains(&id));
        let i = id.index();
        let now = self.now;
        if !self.ports.spi[i].master_enabled()
            || self.ports.wire.as_ref().is_some_and(|w| w.observes(i))
        {
            return self.ports.spi[i].next_event();
        }
        self.ports.spi[i].observe_frame();
        self.ports.spi[i].route_spi(i, &mut self.gpio, C::PIN_SIGNALS, false);
        self.ports.spi[i].sync(now, &mut self.ports.spi_ports[i]);
        self.ports.spi[i].drive_spi(&mut self.gpio);
        let due = self.ports.spi[i].next_event();
        self.ports.update(i, true);
        self.invalidate_ports();
        due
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

    // Instance attachments bypass the mux. Board wires require both ends of CK and WS.
    pub(super) fn refresh_pair_clocks(&mut self) {
        use mimop::bus_component::BusSignal::{Ck, Ws};
        let Some((main, peer)) = self.audio_pair() else {
            return;
        };
        let connected = [main, peer].into_iter().all(|id| {
            self.attached_audio(id).is_none_or(|p| {
                p.route().iter().all(|&(signal, key)| {
                    !matches!(signal, Ck | Ws)
                        || Self::bus_route(&self.gpio, key, signal, id.index() as u8 + 1).is_ok()
                })
            })
        });
        self.ports.audio.as_mut().unwrap().clocks_connected = connected;
    }

    pub(super) fn reroute_ports(&mut self) {
        if let Some(a) = &mut self.ports.audio {
            a.sai.reroute(&mut self.gpio, C::PIN_SIGNALS, self.now);
            self.ports.update_sai();
            self.invalidate_ports();
        }
        self.refresh_pair_clocks();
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
        self.rebuild_port_events();
        self.bump_boundary_generation();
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
            C::bus_af(port, pin, signal, id),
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
        self.refresh_pair_clocks();
        for (i, spi) in self.ports.spi.iter_mut().enumerate() {
            if spi.master_enabled() {
                spi.route_spi(
                    i,
                    &mut self.gpio,
                    C::PIN_SIGNALS,
                    self.ports.wire.as_ref().is_some_and(|w| w.observes(i)),
                );
            }
        }
        if !self.ports.has_routes {
            return;
        }
        use crate::af::BusSignal::*;
        let linked = |id: usize, key: u16, signal| {
            Self::bus_route(&self.gpio, key, signal, id as u8 + 1).is_ok()
        };
        if let Some(w) = &mut self.ports.i2c_wire {
            w.refresh(linked)
        }
        if let Some(wire) = &mut self.ports.wire {
            wire.refresh(linked);
        }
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
        if C::SPI.len() == 4 && matches!(base, 0x40015800 | 0x40015c00) {
            return Some(Target::Sai(usize::from(base == 0x40015c00), off));
        }
        if C::SPI.len() == 4 && base == 0x40004000 {
            return Some(Target::Spdif(off));
        }
        if C::SPI.len() == 5 && matches!(base, 0x40003400 | 0x40004000) {
            return Some(Target::I2sExt(if base == 0x40003400 { 1 } else { 2 }, off));
        }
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
    pub(crate) fn attached_sai(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.ports.audio.as_ref()?.sai.attached(id)
    }
    pub fn sai_port(
        &mut self,
        i: usize,
        j: usize,
    ) -> Option<&mut mimop::components::audio::AudioPort> {
        if C::SPI.len() != 4 || i >= 2 || j >= 2 {
            return None;
        }
        Some(
            self.ports
                .audio
                .get_or_insert_with(Default::default)
                .sai
                .port(i, j),
        )
    }
    /// Applies a change of the RCC registers.
    pub(super) fn rebind_sai(&mut self) {
        if self.ports.audio.is_some() {
            self.bind_sai();
            self.ports.update_sai();
            self.invalidate_ports();
        }
    }
    fn bind_sai(&mut self) {
        let Some(a) = &mut self.ports.audio else {
            return;
        };
        for i in 0..2 {
            let bit = 1 << (22 + i);
            if self.rcc.read(36) & bit != 0 {
                a.sai.reset(i, &mut self.gpio);
                continue;
            }
            let enabled = self.rcc.read(68) & bit != 0;
            a.sai.gate(i, enabled);
            if enabled {
                let ratio = self.rcc.sai_ratio(i);
                for j in 0..2 {
                    a.sai.kernel(i, j, ratio, false, self.now);
                }
            }
        }
    }
    pub(super) fn sai_access(&mut self, i: usize, o: u32, lanes: u32, v: Option<u32>) -> u32 {
        self.ports.audio.get_or_insert_with(Default::default);
        self.bind_sai();
        let sai = &mut self.ports.audio.as_mut().unwrap().sai;
        let o = o & !3;
        let result = if let Some(v) = v {
            let error = {
                let err = sai.write(i, o, v, lanes, self.now).err();
                if err.is_none() && matches!(o, 4 | 36) {
                    sai.route(
                        i,
                        usize::from(o == 36),
                        &mut self.gpio,
                        C::PIN_SIGNALS,
                        self.now,
                    );
                }
                err
            };
            if let Some(e) = error {
                self.attention.set_unsupported(format!("unsupported: {e}"));
            }
            0
        } else {
            sai.read(i, o)
        };
        self.ports.update_sai();
        self.invalidate_ports();
        self.bump_boundary_generation();
        self.service_dma();
        result
    }
    fn spdif_enabled(&self) -> bool {
        C::SPI.len() == 4 && self.rcc.read(0x40) & !self.rcc.read(0x20) & (1 << 16) != 0
    }
    fn spdif_rx(&self) -> Option<&Receiver> {
        self.ports.audio.as_ref()?.rx.as_ref()
    }
    fn spdif_irq(&mut self) {
        let old = self.ports.levels;
        self.ports.levels = (old & !(1 << 11))
            | (u16::from(self.spdif_enabled() && self.spdif_rx().is_some_and(Receiver::irq)) << 11);
        self.ports.changed |= old ^ self.ports.levels;
        self.invalidate_ports();
        let frame = self.spdif_enabled() && self.spdif_rx().is_some_and(Receiver::frame_sync);
        self.drive_signals(signal::SPDIF_FRAME, u32::from(frame) * signal::SPDIF_FRAME);
    }
    pub(super) fn spdif_pad(&mut self, port: usize, pin: usize) {
        if let Some(a) = &mut self.ports.audio
            && a.sai.external(port * 16 + pin, &mut self.gpio, self.now)
        {
            self.invalidate_ports();
            self.service_dma();
        }
        let (input, af) = match (port, pin) {
            (1, 7) => (0, 8),
            (2, 7) => (1, 7),
            (2, 4) => (2, 8),
            (2, 5) => (3, 8),
            _ => return,
        };
        if C::SPI.len() != 4 || Self::pad_af(&self.gpio[port], pin) != Some(af) {
            return;
        }
        if let Some(rx) = self.ports.audio.as_mut().and_then(|a| a.rx.as_mut()) {
            rx.transition(
                input,
                self.gpio[port].pad_levels() & (1 << pin) != 0,
                self.now,
            );
            self.ports.update_sai();
            self.spdif_irq();
            self.service_dma();
        }
    }
    /// One recovered unit interval, with duration in SPDIFRX kernel cycles.
    pub fn spdif_symbol(&mut self, input: u8, level: bool, clocks: u16) {
        if !self.spdif_enabled() {
            return;
        }
        let ready = if self.rcc.read(0x94) & (1 << 29) != 0 {
            1 << 27
        } else {
            1 << 25
        };
        if self.rcc.read(0) & ready == 0 {
            return;
        }
        if let Some(rx) = self.ports.audio.as_mut().and_then(|a| a.rx.as_mut()) {
            rx.symbol(input, level, clocks);
            self.spdif_irq();
            self.service_dma();
        }
    }
    pub(super) fn spdif_access(&mut self, o: u32, lanes: u32, value: Option<u32>) -> u32 {
        if !self.spdif_enabled() {
            return 0;
        }
        let rx = self
            .ports
            .audio
            .get_or_insert_with(Default::default)
            .rx
            .get_or_insert_with(Default::default);
        let result = if let Some(v) = value {
            if let Err(e) = rx.write(o & !3, v, lanes) {
                self.attention.set_unsupported(format!("unsupported: {e}"));
            }
            0
        } else {
            rx.read(o & !3)
        };
        rx.kernel(self.now, self.rcc.spdif_ratio());
        self.ports.update_sai();
        self.spdif_irq();
        self.bump_boundary_generation();
        self.service_dma();
        result
    }
    pub(super) fn refresh_ports(&mut self) {
        if C::SPI.len() == 4
            && let Some(a) = &mut self.ports.audio
            && self.rcc.read(0x20) & (1 << 16) != 0
        {
            a.rx = None;
        }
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
            if let Some(Some(ext)) = self.ports.extensions.get_mut(id.index().wrapping_sub(1)) {
                ext.set_clock_enabled(enabled, self.now);
                ext.drive_i2s(&mut self.gpio);
            }
            if spi.i2s_selected() {
                spi.drive_i2s(&mut self.gpio);
                spi.i2s_kernel(self.rcc.i2s_ratio(id.apb2()), self.now);
            }
        }
        for id in I2cId::ALL {
            let enabled = self.enabled(Target::I2c(id.index(), 0));
            let i = &mut self.ports.i2c[id.index()];
            i.set_apb_divider(clocks.apb1_div, self.now);
            i.set_clock_enabled(enabled, self.now);
        }
        self.rebuild_port_events();
    }
    pub(super) fn rebuild_port_events(&mut self) {
        self.ports.changed = 0;
        self.ports.deadlines = Default::default();
        self.ports.levels = 0;
        if C::SPI.len() == 4 {
            let enabled = self.spdif_enabled();
            if let Some(rx) = self.ports.audio.as_mut().and_then(|a| a.rx.as_mut()) {
                rx.kernel(
                    self.now,
                    if enabled {
                        self.rcc.spdif_ratio()
                    } else {
                        (0, 0)
                    },
                );
            }
            self.ports.update_sai();
            self.ports.changed |= 1 << 11;
            self.spdif_irq();
        }
        for &id in C::SPI {
            let i = id.index();
            self.ports.update(i, self.enabled(Target::Spi(i, 0)));
            self.ports.changed |= 1 << i;
        }
        for id in I2cId::ALL {
            let i = id.index();
            self.ports.update(5 + i, self.enabled(Target::I2c(i, 0)));
            self.ports.changed |= 3 << (5 + 2 * i);
        }
        self.invalidate_ports();
    }
    pub(super) fn invalidate_ports(&mut self) {
        self.events_dirty.set(true);
        if self.ports.changed != 0 {
            self.irq_sample_mask &= !IRQ_PORTS_HELD;
            self.irq_sample_mask |= IRQ_PORTS;
        }
    }
    pub(crate) fn sample_ports(&mut self, mut set: impl FnMut(usize, bool)) -> bool {
        let mut changed = std::mem::take(&mut self.ports.changed) | self.ports.levels;
        while changed != 0 {
            let bit = changed.trailing_zeros() as usize;
            changed &= changed - 1;
            let irq = if bit >= 12 {
                [87, 91][bit - 12]
            } else if bit == 11 {
                94
            } else if bit < 5 {
                SpiId::ALL[bit].irq()
            } else {
                let id = I2cId::ALL[(bit - 5) / 2];
                if (bit - 5).is_multiple_of(2) {
                    id.ev_irq()
                } else {
                    id.er_irq()
                }
            };
            set(irq, self.ports.levels & (1 << bit) != 0);
        }
        self.ports.levels != 0
    }
    // Keep mux resolution and kernel selection out of the data-register path.
    #[cold]
    fn write_spi_config(&mut self, i: usize, offset: u32, v: u32, lanes: u32) {
        use crate::spi::reg::*;
        let spi = &mut self.ports.spi[i];
        if offset == I2SCFGR {
            spi.release_i2s(&mut self.gpio);
        }
        spi.write(offset, v, lanes, self.now);
        if matches!(offset, CR1 | CR2 | I2SCFGR) {
            spi.route_spi(
                i,
                &mut self.gpio,
                C::PIN_SIGNALS,
                self.ports.wire.as_ref().is_some_and(|w| w.observes(i)),
            );
        }
        if matches!(offset, I2SCFGR | I2SPR) && spi.i2s_selected() {
            spi.route_i2s(i, &mut self.gpio, C::PIN_SIGNALS);
            if offset == I2SCFGR {
                spi.i2s_kernel(self.rcc.i2s_ratio(SpiId::ALL[i].apb2()), self.now);
            }
        }
    }
    pub(super) fn port_access(&mut self, target: Target, lanes: u32, write: Option<u32>) -> u32 {
        let now = self.now;
        let (index, result, unsupported) = match target {
            Target::I2sExt(i, o) => {
                self.ports.sync(now, self.enabled_mask, &mut self.gpio);
                let ext = self.ports.extensions[i - 1].get_or_insert_with(|| Box::new(Spi::new()));
                let o = o & !3;
                let value = if let Some(v) = write {
                    if o == crate::spi::reg::I2SCFGR && v & lanes & 0x200 != 0 {
                        self.attention
                            .set_unsupported("unsupported: I2S extension master".into());
                        return 0;
                    }
                    if o == crate::spi::reg::I2SCFGR {
                        ext.release_i2s(&mut self.gpio);
                        ext.write(o, v, lanes, now);
                        ext.route_extension(i, &mut self.gpio, C::PIN_SIGNALS);
                    } else if matches!(o, 4 | 8 | 12) {
                        ext.write(o, v, lanes, now);
                    }
                    0
                } else {
                    ext.read_lanes(o, lanes, now)
                };
                (i, value, ext.unsupported())
            }
            Target::Spi(i, o) => {
                if self.ports.deadlines.at(i).is_some_and(|end| end <= now) {
                    self.ports.sync(now, self.enabled_mask, &mut self.gpio);
                }
                let spi = &mut self.ports.spi[i];
                let offset = o & !3;
                let value = if let Some(v) = write {
                    if offset == crate::spi::reg::DR {
                        spi.write(offset, v, lanes, now);
                    } else {
                        self.write_spi_config(i, offset, v, lanes);
                    }
                    let spi = &mut self.ports.spi[i];
                    spi.drive_spi(&mut self.gpio);
                    if self.ports.wire.as_ref().is_some_and(|w| w.observes(i)) {
                        spi.observe_frame();
                    }
                    0
                } else if offset == crate::spi::reg::SR
                    && let Some(sr) = spi.poll_status()
                {
                    return sr;
                } else {
                    spi.read_lanes(offset, lanes, now)
                };
                let reason = self.ports.spi[i].unsupported();
                (i, value, reason)
            }
            Target::I2c(i, o) => {
                if write.is_none()
                    && o & !3 == crate::i2c::reg::SR1
                    && self.ports.deadlines.at(5 + i).is_none_or(|d| d > now)
                {
                    return self.ports.i2c[i].read_status();
                }
                if self.ports.i2c_wire.is_some() {
                    self.ports.sync(now, self.enabled_mask, &mut self.gpio);
                } else {
                    self.ports.i2c[i].sync(now, &mut self.ports.i2c_ports[i]);
                }
                let ip = &mut self.ports.i2c[i];
                let value = if let Some(v) = write {
                    ip.write(o & !3, v, lanes, now);
                    0
                } else {
                    ip.read(o & !3, now)
                };
                (5 + i, value, ip.unsupported())
            }
            _ => unreachable!(),
        };
        if let Some(reason) = unsupported {
            self.attention
                .set_unsupported(format!("unsupported: {reason}"));
        }
        let old = self.ports.deadlines.next();
        self.ports.update(index, true);
        self.bump_boundary_generation();
        if old != self.ports.deadlines.next() || self.ports.changed != 0 {
            self.invalidate_ports();
        }
        self.service_dma();
        result
    }

    pub(super) fn port_request(&self, request: SerialRequest, dir: u32) -> bool {
        match request {
            SerialRequest::Sai(i, j) => self
                .ports
                .audio
                .as_ref()
                .is_some_and(|a| a.sai.dma(i, j, dir == 1)),
            SerialRequest::Spdif(control) => {
                self.spdif_enabled()
                    && self.spdif_rx().is_some_and(|r| {
                        if control {
                            r.control_dma()
                        } else {
                            r.data_dma()
                        }
                    })
            }
            SerialRequest::I2sExt(id) => {
                self.enabled(Target::Spi(id.index(), 0))
                    && self.ports.extensions[id.index() - 1]
                        .as_ref()
                        .is_some_and(|ext| {
                            if dir == 0 {
                                ext.rx_dma_request()
                            } else {
                                ext.tx_dma_request()
                            }
                        })
            }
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
        if self.ports.dma_enabled == 0 {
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

use mimop_stm32_common::ip::i2c_line;

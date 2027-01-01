//! Pin-routed bus components shared by boards with different packages and pin muxes.
use crate::bus_component::{
    BusComponentInfo,
    BusComponentModel::*,
    BusComponentSpec,
    BusSignal::{self, *},
    BusSignalRoute, ResolvedComponent, resolve_component,
};
use crate::components::{
    external::Component,
    i2c_target::I2cTarget,
    i2c_target::{I2cComponent, I2cLink, I2cPort, I2cRoute},
    spi_target::SpiTarget,
    spi_target::{Attachment, SpiComponent, SpiPort, SpiRoute},
};

/// Keep mux refresh allocation-free even for disconnected pads.
pub enum RouteError {
    Invalid,
    Mode(u32, u32),
    Alternate(u32, u32),
    Config(&'static str),
}
impl RouteError {
    pub fn check_af(moder: u32, afr: u32, pin: usize, required: Option<u32>) -> Result<(), Self> {
        let need = required.ok_or(Self::Invalid)?;
        let mode = moder >> (2 * pin) & 3;
        let af = afr >> (4 * (pin % 8)) & 15;
        if mode != 2 {
            Err(Self::Mode(mode, need))
        } else if af != need {
            Err(Self::Alternate(af, need))
        } else {
            Ok(())
        }
    }
    pub fn explain(self) -> String {
        match self {
            Self::Invalid => "invalid controller pad".into(),
            Self::Config(s) => s.into(),
            Self::Mode(mode, af) => format!(
                "MODER={}, needs AF{af}",
                ["input", "output", "AF", "analog"][mode as usize]
            ),
            Self::Alternate(now, af) => format!("AF{now}, needs AF{af}"),
        }
    }
}

/// Controller numbers are one-based throughout, including in saved state.
pub trait PinWiring {
    type Pad: Copy + Eq;
    fn wired(&self) -> &[(BusComponentSpec, u8)];
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)>;
    fn instances(&self, spi: bool) -> Vec<u8>;
    fn pad(&self, name: &str) -> Option<(Self::Pad, String)>;
    fn route_error(&self, pad: Self::Pad, signal: BusSignal, id: u8) -> Option<String>;
    fn route_label(&self, pad: Self::Pad, signal: BusSignal, instance: u8) -> Option<String>;
    /// Whether one route setting covers all pads of a controller, so a
    /// component may not mix labels (F1 AFIO remap instead of per-pad AF).
    fn exclusive_routes(&self) -> bool {
        false
    }
    fn pad_key(pad: Self::Pad) -> u16;
    fn sai_pad(&self, _pad: Self::Pad, _signal: BusSignal, _id: u8) -> Option<(u32, bool)> {
        None
    }
    fn wired_sai(&self, _id: u8) -> Option<&crate::components::audio::AudioPort> {
        None
    }
    fn attach_sai(&mut self, _id: u8, _route: Vec<(BusSignal, u16)>) -> Result<(), String> {
        Err("board does not support SAI".into())
    }
    fn wired_audio(&self, _id: u8) -> Option<&crate::components::audio::AudioPort> {
        None
    }
    fn audio_pair(&self) -> Option<(u8, u8)> {
        None
    }
    fn attach_audio_peer(
        &mut self,
        _source: u8,
        _id: u8,
        _route: Vec<(BusSignal, u16)>,
    ) -> Result<(), String> {
        Err("board does not support paired I2S clocks".into())
    }
    fn attach_audio_routed(
        &mut self,
        _id: u8,
        _route: Vec<(BusSignal, u16)>,
    ) -> Result<(), String> {
        Err("board does not support audio routing".into())
    }
    fn wired_spi_port(&self, instance: u8) -> &SpiPort;
    fn wired_i2c_port(&self, instance: u8) -> &I2cPort;
    fn attach_spi_routed(
        &mut self,
        instance: u8,
        model: SpiComponent,
        cs: Option<Self::Pad>,
        sck: Self::Pad,
        mosi: Option<Self::Pad>,
        miso: Option<Self::Pad>,
    );
    fn attach_i2c_routed(
        &mut self,
        instance: u8,
        model: I2cComponent,
        scl: Self::Pad,
        sda: Self::Pad,
    );

    /// Attach a host model after resolving its declaration against the board.
    fn attach_spi_target(&mut self, target: Box<dyn SpiTarget>) -> Result<usize, String> {
        let spec = declaration(target.as_ref(), None);
        let r = resolve(self, &spec, self.wired())?;
        let id = r.instance;
        self.attach_spi_routed(
            id,
            SpiComponent::Custom(target),
            r.pad(Cs),
            r.pad(Sck).unwrap(),
            r.pad(Mosi),
            r.pad(Miso),
        );
        let index = self.wired().len();
        self.wired_mut().push((r.spec, id));
        Ok(index)
    }
    fn attach_i2c_target(&mut self, target: Box<dyn I2cTarget>) -> Result<usize, String> {
        let spec = declaration(target.as_ref(), Some(target.address()));
        let r = resolve(self, &spec, self.wired())?;
        let id = r.instance;
        self.attach_i2c_routed(
            id,
            I2cComponent::Custom(target),
            r.pad(Scl).unwrap(),
            r.pad(Sda).unwrap(),
        );
        let index = self.wired().len();
        self.wired_mut().push((r.spec, id));
        Ok(index)
    }
    fn attach_wired(&mut self, spec: &BusComponentSpec) -> Result<usize, String> {
        if matches!(spec.model, CustomSpi | CustomI2c) {
            return Err("custom components require a target".into());
        }
        let resolved = resolve(self, spec, self.wired())?;
        let id = resolved.instance;
        let pin = |s| resolved.pad(s);
        if spec.model == Sai {
            self.attach_sai(id, audio_route::<Self>(&resolved))?;
        } else if let AudioPeer { source } = spec.model {
            self.attach_audio_peer(source, id, audio_route::<Self>(&resolved))?;
        } else if spec.is_audio() {
            self.attach_audio_routed(id, audio_route::<Self>(&resolved))?;
        } else if spec.is_spi() {
            let model = match spec.model {
                St7789 {
                    width,
                    height,
                    offset,
                } => {
                    SpiComponent::St7789(Box::new(crate::components::st7789::Display::with_offset(
                        [Dc, Rst, Bl].map(|s| Self::pad_key(pin(s).unwrap())),
                        width,
                        height,
                        offset,
                    )))
                }
                SpiLoopback => SpiComponent::Loopback,
                SpiEcho => SpiComponent::echo(),
                SpiRegisterFile => SpiComponent::register_file(),
                SpiNorW25q16 => SpiComponent::nor(),
                _ => unreachable!(),
            };

            self.attach_spi_routed(id, model, pin(Cs), pin(Sck).unwrap(), pin(Mosi), pin(Miso));
        } else {
            let addr = spec.address.unwrap();
            let model = match spec.model {
                I2cEeprom(p) => {
                    I2cComponent::eeprom24(addr, p.size(), p.page_size(), p.address_bytes())
                }
                I2cRegisterFile => I2cComponent::register_file(addr),
                _ => unreachable!(),
            };

            self.attach_i2c_routed(id, model, pin(Scl).unwrap(), pin(Sda).unwrap());
        }
        let wired = self.wired_mut();
        let index = wired.len();
        wired.push((resolved.spec, id));
        Ok(index)
    }

    fn wired_info(&self) -> Vec<BusComponentInfo> {
        let wired = self.wired();
        wired
            .iter()
            .enumerate()
            .map(|(index, (spec, id))| {
                let n = ordinal(wired, index);
                let instance = if spec.model == Sai {
                    format!("SAI{}", crate::bus_component::sai_block(*id))
                } else {
                    format!(
                        "{}{id}",
                        if spec.is_audio() {
                            "I2S"
                        } else if spec.is_spi() {
                            "SPI"
                        } else {
                            "I2C"
                        }
                    )
                };
                let signals: Vec<_> = spec
                    .pins
                    .iter()
                    .filter(|(sig, _)| *sig != Cs)
                    .map(|&(sig, ref pin)| {
                        let signal = sig.key().to_ascii_uppercase();
                        let pad = self.pad(pin).unwrap().0;
                        let reason = if spec.model == Sai {
                            self.sai_pad(pad, sig, *id)
                                .and_then(|(af, ok)| (!ok).then(|| format!("requires AF{af}")))
                        } else {
                            self.route_error(pad, sig, *id)
                        }
                        .map(|why| format!("{signal} {pin} ({instance}_{signal}): {why}"));
                        BusSignalRoute {
                            signal,
                            pin: pin.clone(),
                            linked: reason.is_none(),
                            reason,
                        }
                    })
                    .collect();
                let (ever_routed, selected) = if spec.is_audio() {
                    let p = if spec.model == Sai {
                        self.wired_sai(*id)
                    } else {
                        self.wired_audio(*id)
                    };
                    (p.is_some_and(|a| a.ever_routed()), None)
                } else if spec.is_spi() {
                    let (peer, _) = spi_peers(self.wired_spi_port(*id)).nth(n).unwrap();
                    (peer.ever_routed, Some(peer.selected))
                } else {
                    let (link, _) = i2c_peers(self.wired_i2c_port(*id)).nth(n).unwrap();
                    (link.ever_routed, None)
                };
                BusComponentInfo {
                    ever_routed,
                    routed: signals.iter().all(|r| r.linked),
                    signals,
                    instance,
                    index,
                    spec: spec.clone(),
                    selected,
                }
            })
            .collect()
    }

    fn validate_wired(&self) -> Result<(), String> {
        let wired = self.wired();
        let spi_count = self
            .instances(true)
            .into_iter()
            .map(|id| spi_peers(self.wired_spi_port(id)).count())
            .sum::<usize>();
        let i2c_count = self
            .instances(false)
            .into_iter()
            .map(|id| i2c_peers(self.wired_i2c_port(id)).count())
            .sum::<usize>();
        let audio_count = self
            .instances(true)
            .into_iter()
            .filter(|&id| self.wired_audio(id).is_some_and(|a| !a.route().is_empty()))
            .count();
        let sai_count = (1..=8)
            .filter(|&id| self.wired_sai(id).is_some_and(|p| !p.route().is_empty()))
            .count();
        if wired.len() != spi_count + i2c_count + audio_count + sai_count {
            return Err("bus component count".into());
        }
        for (index, (spec, id)) in wired.iter().enumerate() {
            let resolved = resolve(self, spec, &wired[..index])?;
            let n = ordinal(wired, index);
            let invalid = || format!("inconsistent bus component {index}");
            let pin = |s| resolved.pad(s).map(Self::pad_key);
            if let AudioPeer { source } = spec.model
                && self.audio_pair() != Some((source, *id))
            {
                return Err(invalid());
            }
            let matches = if spec.is_audio() {
                let p = if spec.model == Sai {
                    self.wired_sai(resolved.instance)
                } else {
                    self.wired_audio(resolved.instance)
                };
                p.is_some_and(|a| a.route() == audio_route::<Self>(&resolved))
            } else if spec.is_spi() {
                let (d, route) = spi_peers(self.wired_spi_port(resolved.instance))
                    .nth(n)
                    .ok_or_else(invalid)?;
                let expected = SpiRoute {
                    sck: pin(Sck).unwrap(),
                    mosi: pin(Mosi),
                    miso: pin(Miso),
                };
                route == expected
                    && d.cs == pin(Cs)
                    && d.model.matches_wiring(spec, pin, |decl| {
                        resolve(self, &decl, &wired[..index]).is_ok_and(|r| r.spec == *spec)
                    })
            } else {
                let (link, d) = i2c_peers(self.wired_i2c_port(resolved.instance))
                    .nth(n)
                    .ok_or_else(invalid)?;
                let expected = I2cRoute {
                    scl: pin(Scl).unwrap(),
                    sda: pin(Sda).unwrap(),
                };
                link.route == Some(expected)
                    && d.matches_wiring(spec, |decl| {
                        resolve(self, &decl, &wired[..index]).is_ok_and(|r| r.spec == *spec)
                    })
            };
            if !matches || resolved.spec != *spec || resolved.instance != *id {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

/// Convert a target declaration to the same representation as built-in wiring.
pub fn declaration(target: &dyn Component, address: Option<u8>) -> BusComponentSpec {
    let mut pins = target.pins();
    pins.sort_unstable_by_key(|p| p.0);
    for (_, pin) in &mut pins {
        pin.make_ascii_uppercase()
    }
    BusComponentSpec {
        model: if address.is_some() {
            CustomI2c
        } else {
            CustomSpi
        },
        pins,
        address,
        instance: None,
    }
}

fn audio_route<W: PinWiring + ?Sized>(
    resolved: &ResolvedComponent<W::Pad>,
) -> Vec<(BusSignal, u16)> {
    resolved
        .spec
        .pins
        .iter()
        .map(|&(signal, _)| (signal, W::pad_key(resolved.pad(signal).unwrap())))
        .collect()
}

fn resolve<W: PinWiring + ?Sized>(
    board: &W,
    spec: &BusComponentSpec,
    prior: &[(BusComponentSpec, u8)],
) -> Result<ResolvedComponent<W::Pad>, String> {
    if spec.model == Sai {
        return resolve_component(
            spec,
            prior,
            &[1, 2, 3, 4, 5, 6, 7, 8],
            |name| board.pad(name),
            |pad, signal, id| {
                board
                    .sai_pad(pad, signal, id)
                    .map(|(af, _)| format!("AF{af}"))
            },
            false,
        );
    }
    resolve_component(
        spec,
        prior,
        &board.instances(spec.is_spi()),
        |name| board.pad(name),
        |pad, signal, id| board.route_label(pad, signal, id),
        board.exclusive_routes(),
    )
}

// Instance-mode peers can be interleaved with routed peers on each controller.
fn spi_peers(port: &SpiPort) -> impl Iterator<Item = (&Attachment, SpiRoute)> {
    port.components().iter().filter_map(|d| Some((d, d.route?)))
}

fn i2c_peers(p: &I2cPort) -> impl Iterator<Item = (&I2cLink, &I2cComponent)> {
    p.routes()
        .iter()
        .zip(p.components())
        .filter(|(link, _)| link.route.is_some())
}

fn ordinal(wired: &[(BusComponentSpec, u8)], index: usize) -> usize {
    let (spec, id) = &wired[index];
    wired[..index]
        .iter()
        .filter(|(s, n)| n == id && s.is_spi() == spec.is_spi() && !s.is_audio())
        .count()
}

#[cfg(test)]
mod tests;

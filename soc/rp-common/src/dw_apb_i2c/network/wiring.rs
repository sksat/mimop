//! Resolve RP I2C targets only at attachment and restore. The port already
//! stores the physical route, so it needs no second table of pin names.
use super::Network;
use crate::spi::SpiBus;
use mimop_components::{
    bus_wiring::{PinWiring, declaration},
    i2c_target::{I2cComponent, I2cRoute, I2cTarget},
    spi_target::SpiTarget,
};
use mimop_core::bus_component::{BusComponentSpec, BusSignal::*, resolve_component};

type Connections = Vec<(BusComponentSpec, u8)>;

// RP2040 §2.19.2 and RP2350 §9.4. Each quartet has SDA0,SCL0,SDA1,SCL1.
fn resolve(
    spi: &SpiBus,
    prior: &mut Connections,
    t: &dyn I2cTarget,
) -> Result<(usize, I2cRoute), String> {
    let spec = declaration(t, Some(t.address()));
    let r = resolve_component(
        &spec,
        prior,
        &[1, 2],
        |name| spi.pad(name),
        |pin, s, id| {
            let offset = match s {
                Sda => 0,
                Scl => 1,
                _ => return None,
            };
            (pin % 4 == 2 * u16::from(id - 1) + offset).then(|| "FUNCSEL 3".into())
        },
        false,
    )?;
    let route = I2cRoute {
        sda: r.pad(Sda).unwrap(),
        scl: r.pad(Scl).unwrap(),
    };
    prior.push((r.spec, r.instance));
    Ok((usize::from(r.instance - 1), route))
}

impl Network {
    pub fn component_info(&self, spi: &SpiBus) -> Vec<mimop_core::bus_component::BusComponentInfo> {
        use mimop_core::bus_component::{BusComponentInfo, BusSignalRoute};
        let mut info = spi.info();
        for (id, line) in self.lines.iter().enumerate() {
            let port = &line.bus.port;
            for (link, model) in port.routes().iter().zip(port.components()) {
                let (Some(_), I2cComponent::Custom(t)) = (link.route, model) else {
                    continue;
                };
                let spec = declaration(t.as_ref(), Some(t.address()));
                let signals = spec
                    .pins
                    .iter()
                    .map(|(signal, pin)| BusSignalRoute {
                        signal: signal.key().to_ascii_uppercase(),
                        pin: pin.clone(),
                        linked: link.linked,
                        reason: (!link.linked)
                            .then(|| "I2C requires FUNCSEL 3 on both pads".into()),
                    })
                    .collect();
                info.push(BusComponentInfo {
                    index: info.len(),
                    instance: format!("I2C{id}"),
                    signals,
                    spec,
                    routed: link.linked,
                    ever_routed: link.ever_routed,
                    selected: None,
                });
            }
        }
        info
    }

    fn connections(&self, spi: &SpiBus) -> Result<Connections, String> {
        let mut prior = spi.wired().to_vec();
        for (index, line) in self.lines.iter().enumerate() {
            let port = &line.bus.port;
            for (link, model) in port.routes().iter().zip(port.components()) {
                if let Some(route) = link.route {
                    let I2cComponent::Custom(t) = model else {
                        return Err("missing RP I2C target declaration".into());
                    };
                    if resolve(spi, &mut prior, t.as_ref())? != (index, route) {
                        return Err("inconsistent RP I2C route".into());
                    }
                }
            }
        }
        Ok(prior)
    }

    pub fn validate_routes(&self, spi: &SpiBus) -> Result<(), mimop_core::state::StateError> {
        self.connections(spi)
            .map(|_| ())
            .map_err(mimop_core::state::StateError::InvalidState)
    }

    pub fn attach_i2c_target(
        &mut self,
        spi: &SpiBus,
        t: Box<dyn I2cTarget>,
    ) -> Result<usize, String> {
        let mut prior = self.connections(spi)?;
        let (index, route) = resolve(spi, &mut prior, t.as_ref())?;
        Ok(self
            .port(index)
            .attach_routed(I2cComponent::Custom(t), route))
    }

    pub fn attach_spi_target(
        &self,
        spi: &mut SpiBus,
        t: Box<dyn SpiTarget>,
    ) -> Result<usize, String> {
        self.check_spi(spi, &declaration(t.as_ref(), None))?;
        spi.attach_spi_target(t)
    }

    pub fn check_spi(&self, spi: &SpiBus, spec: &BusComponentSpec) -> Result<(), String> {
        let prior = self.connections(spi)?;
        if prior.len() != spi.wired().len() {
            resolve_component(
                spec,
                &prior,
                &[1, 2],
                |name| spi.pad(name),
                |p, s, n| spi.route_label(p, s, n),
                false,
            )?;
        }
        Ok(())
    }

    /// Retain external parts on an MCU reset, without retaining controller events.
    pub fn inherit_targets(&mut self, old: &mut Self) {
        for (line, prior) in self.lines.iter_mut().zip(&mut old.lines) {
            if prior.bus.port.has_routes() {
                line.bus.port = std::mem::take(&mut prior.bus.port);
                line.bus.port.stop();
                line.bus.port.refresh_links(|_| false);
            }
        }
    }
}

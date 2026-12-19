use super::*;
use essiun_core::bus_device::{
    BusDeviceModel::*,
    BusSignal::{self, *},
    check_conflicts,
};
use essiun_stm32f411::{
    gpio::{Pad, pad_key},
    i2c::{I2cLink, I2cRoute},
    spi::{Attachment, SpiPads, SpiRoute},
};

enum Wiring {
    Spi(SpiId, Option<Pad>, SpiPads),
    I2c(I2cId, (Pad, Pad)),
}

fn bus(spec: &BusDeviceSpec) -> &'static str {
    if spec.is_spi() { "SPI" } else { "I2C" }
}

impl<B: NucleoProfile> Nucleo64F4<B> {
    fn resolve(
        &self,
        spec: &BusDeviceSpec,
        prior: &[(BusDeviceSpec, u8)],
    ) -> Result<(BusDeviceSpec, u8, Wiring), String> {
        // Public fields and deserialized specs need the same checks as CLI input.
        if spec.to_string().parse::<BusDeviceSpec>()? != *spec {
            return Err("invalid device spec".into());
        }
        let mut spec = spec.clone();
        let mut pads = Vec::new();
        for (signal, name) in &mut spec.pins {
            // LQFP64 omits PB11 and all of D except PD2. PH0/1 lie outside the snapshot.
            let pad = match self.pin_by_name(name) {
                Some(n @ (0..=26 | 28..=47 | 50)) => {
                    (PORTS[usize::from(n / 16)], usize::from(n % 16))
                }
                _ if name == "PH0" => (PortId::H, 0),
                _ if name == "PH1" => (PortId::H, 1),
                _ => return Err(format!("unknown or unbonded pin {name}")),
            };
            *name = format!("P{:?}{}", pad.0, pad.1);
            if pads.iter().any(|&(_, p)| p == pad) {
                return Err(format!("duplicate pin {name}"));
            }
            pads.push((*signal, pad));
        }
        let mut candidates = Vec::new();
        let mut consider = |n: u8| {
            let mut afs = Vec::new();
            for &(signal, (port, pin)) in &pads {
                if signal == Cs {
                    continue;
                }
                let Some(af) = B::Chip::bus_af(port, pin, signal, n) else {
                    return;
                };
                if !afs.contains(&af) {
                    afs.push(af);
                }
            }
            candidates.push((n, afs));
        };
        if spec.is_spi() {
            for id in B::Chip::SPI {
                consider(id.index() as u8 + 1);
            }
        } else {
            for id in I2cId::ALL {
                consider(id.index() as u8 + 1);
            }
        }
        let kind = bus(&spec);
        let id = match (spec.instance, candidates.as_slice()) {
            (_, []) => return Err(format!("no matching {kind} instance for {spec}")),
            (Some(n), _) if candidates.iter().any(|(id, _)| *id == n) => n,
            (Some(n), _) => return Err(format!("{kind}{n} does not match pins in {spec}")),
            (None, [(n, _)]) => *n,
            _ => {
                let choices = candidates
                    .iter()
                    .map(|(id, afs)| {
                        let afs = afs
                            .iter()
                            .map(|af| format!("AF{af}"))
                            .collect::<Vec<_>>()
                            .join("/");
                        format!("{kind}{id} ({afs})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "ambiguous: {choices}; add {}=N",
                    kind.to_ascii_lowercase()
                ));
            }
        };
        check_conflicts(prior, &spec, id)?;
        let pin = |s: BusSignal| {
            pads.iter()
                .find(|(signal, _)| *signal == s)
                .map(|(_, pad)| *pad)
        };
        let i = usize::from(id - 1);
        let wiring = if spec.is_spi() {
            Wiring::Spi(
                SpiId::ALL[i],
                pin(Cs),
                (pin(Sck).unwrap(), pin(Mosi), pin(Miso)),
            )
        } else {
            Wiring::I2c(I2cId::ALL[i], (pin(Scl).unwrap(), pin(Sda).unwrap()))
        };
        Ok((spec, id, wiring))
    }

    pub(super) fn attach_device(&mut self, spec: &BusDeviceSpec) -> Result<usize, String> {
        let (spec, id, wiring) = self.resolve(spec, &self.devices)?;
        match wiring {
            Wiring::Spi(port, cs, pads) => {
                let model = match spec.model {
                    SpiLoopback => SpiDeviceModel::Loopback,
                    SpiEcho => SpiDeviceModel::echo(),
                    SpiRegisterFile => SpiDeviceModel::register_file(),
                    SpiNorW25q16 => SpiDeviceModel::nor(),
                    _ => unreachable!(),
                };
                self.system.attach_spi_device_routed(port, model, cs, pads);
            }
            Wiring::I2c(port, pads) => {
                let addr = spec.address.unwrap();
                let model = match spec.model {
                    I2cEeprom(p) => {
                        I2cDeviceModel::eeprom24(addr, p.size(), p.page_size(), p.address_bytes())
                    }
                    I2cRegisterFile => I2cDeviceModel::register_file(addr),
                    _ => unreachable!(),
                };
                self.system.attach_i2c_device_routed(port, model, pads);
            }
        }
        let index = self.devices.len();
        self.devices.push((spec, id));
        Ok(index)
    }

    // Instance-mode peers can be interleaved with routed peers on each controller.
    fn spi_peers(&self, id: SpiId) -> impl Iterator<Item = (&Attachment, SpiRoute)> {
        self.spi_port(id)
            .devices()
            .iter()
            .filter_map(|d| Some((d, d.route?)))
    }

    fn i2c_peers(&self, id: I2cId) -> impl Iterator<Item = (&I2cLink, &I2cDeviceModel)> {
        let p = self.i2c_port(id);
        p.routes()
            .iter()
            .zip(p.devices())
            .filter(|(link, _)| link.route.is_some())
    }

    fn ordinal(&self, index: usize) -> usize {
        let (spec, id) = &self.devices[index];
        self.devices[..index]
            .iter()
            .filter(|(s, n)| n == id && s.is_spi() == spec.is_spi())
            .count()
    }

    pub(super) fn device_info(&self, index: usize) -> BusDeviceInfo {
        let (spec, id) = &self.devices[index];
        let i = usize::from(*id - 1);
        let n = self.ordinal(index);
        let (routed, selected) = if spec.is_spi() {
            let (d, r) = self.spi_peers(SpiId::ALL[i]).nth(n).unwrap();
            (
                d.links.sck
                    && (r.mosi.is_none() || d.links.mosi)
                    && (r.miso.is_none() || d.links.miso),
                Some(d.selected),
            )
        } else {
            let (d, _) = self.i2c_peers(I2cId::ALL[i]).nth(n).unwrap();
            (d.linked, None)
        };
        BusDeviceInfo {
            index,
            spec: spec.clone(),
            instance: format!("{}{id}", bus(spec)),
            routed,
            selected,
        }
    }

    pub(super) fn validate_devices(&self) -> Result<(), String> {
        let spi_count = B::Chip::SPI
            .iter()
            .map(|&id| self.spi_peers(id).count())
            .sum::<usize>();
        let i2c_count = I2cId::ALL
            .iter()
            .map(|&id| self.i2c_peers(id).count())
            .sum::<usize>();
        if self.devices.len() != spi_count + i2c_count {
            return Err("bus device count".into());
        }
        for (index, (spec, id)) in self.devices.iter().enumerate() {
            let (canonical, resolved, wiring) = self.resolve(spec, &self.devices[..index])?;
            let n = self.ordinal(index);
            let invalid = || format!("inconsistent bus device {index}");
            let matches = match wiring {
                Wiring::Spi(port, cs, (sck, mosi, miso)) => {
                    let (d, route) = self.spi_peers(port).nth(n).ok_or_else(invalid)?;
                    let expected = SpiRoute {
                        sck: pad_key(sck),
                        mosi: mosi.map(pad_key),
                        miso: miso.map(pad_key),
                    };
                    let model = match (&d.model, spec.model) {
                        (SpiDeviceModel::Loopback, SpiLoopback)
                        | (SpiDeviceModel::Echo { .. }, SpiEcho)
                        | (SpiDeviceModel::RegisterFile { .. }, SpiRegisterFile) => true,
                        (SpiDeviceModel::Nor { storage, .. }, SpiNorW25q16) => {
                            storage.len() == 2 * 1024 * 1024
                        }
                        _ => false,
                    };
                    model && route == expected && d.cs == cs.map(pad_key)
                }
                Wiring::I2c(port, (scl, sda)) => {
                    let (link, d) = self.i2c_peers(port).nth(n).ok_or_else(invalid)?;
                    let expected = I2cRoute {
                        scl: pad_key(scl),
                        sda: pad_key(sda),
                    };
                    let model = match (d, spec.model) {
                        (I2cDeviceModel::RegisterFile { address, .. }, I2cRegisterFile) => {
                            Some(*address) == spec.address
                        }
                        (
                            I2cDeviceModel::Eeprom24 {
                                address,
                                memory,
                                page_size,
                                address_bytes,
                                ..
                            },
                            I2cEeprom(part),
                        ) => {
                            Some(*address) == spec.address
                                && memory.len() == part.size()
                                && *page_size == part.page_size()
                                && *address_bytes == part.address_bytes()
                        }
                        _ => false,
                    };
                    model && link.route == Some(expected)
                }
            };
            if !matches || canonical != *spec || resolved != *id {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

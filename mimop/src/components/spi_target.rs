//! Frame-level SPI targets. Values use wire order, most significant bit first.
use crate::components::spi_nor::{LineLevels, SpiNor};
use crate::state::{RestoreState, StateError};
use serde::{Deserialize, Serialize};

pub trait SpiTarget:
    crate::components::external::Component + crate::components::external::CloneSpi
{
    fn select(&mut self, selected: bool);
    /// Exchange the low 1..=16 bits, simultaneously in both directions.
    /// A 17..=32-bit SPI frame reaches components as two exchanges in
    /// wire order, first the leading 1..=16 bits, then the final 16 bits.
    fn exchange(&mut self, mosi: u16, bits: u8) -> u16;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SpiComponent {
    Loopback,
    /// Previous MOSI, initially zero and cleared on deselection.
    Echo {
        previous: u16,
    },
    /// Byte frames only. The first byte after selection sets the low seven
    /// address bits and chooses read (bit 7 set) or write (clear). Each subsequent
    /// byte reads or writes one register, incrementing modulo 256. Command and
    /// write responses are zero. Other frame sizes are ignored.
    RegisterFile {
        // Fixed dimensions keep the serialized array length invariant with serde.
        regs: Box<[[u8; 16]; 16]>,
        command: Option<(u8, bool)>,
    },
    /// Single-lane W25Q with private, initially erased storage.
    Nor {
        flash: Box<SpiNor>,
        storage: Vec<u8>,
    },
    St7789(Box<crate::components::st7789::Display>),
    Custom(Box<dyn SpiTarget>),
}

impl SpiComponent {
    pub(crate) fn matches_wiring(
        &self,
        spec: &crate::bus_component::BusComponentSpec,
        pin: impl Fn(crate::bus_component::BusSignal) -> Option<u16>,
        matches: impl FnOnce(crate::bus_component::BusComponentSpec) -> bool,
    ) -> bool {
        use crate::bus_component::{BusComponentModel::*, BusSignal::*};
        let model = match self {
            Self::Custom(t) => {
                return matches(crate::components::bus_wiring::declaration(t.as_ref(), None));
            }
            Self::Loopback => SpiLoopback,
            Self::Echo { .. } => SpiEcho,
            Self::RegisterFile { .. } => SpiRegisterFile,
            Self::Nor { storage, .. } if storage.len() == 2 * 1024 * 1024 => SpiNorW25q16,
            Self::St7789(d) if [Dc, Rst, Bl].map(pin) == d.pins.map(Some) => St7789 {
                width: d.width,
                height: d.height,
                offset: d.offset,
            },
            _ => return false,
        };
        spec.model == model
    }

    pub fn echo() -> Self {
        Self::Echo { previous: 0 }
    }

    pub fn register_file() -> Self {
        Self::RegisterFile {
            regs: Box::default(),
            command: None,
        }
    }

    pub fn nor() -> Self {
        let flash = Box::<SpiNor>::default();
        Self::Nor {
            storage: vec![255; flash.capacity],
            flash,
        }
    }
}

fn mask(bits: u8) -> u16 {
    u16::MAX >> (16 - bits)
}

impl SpiComponent {
    pub fn select(&mut self, selected: bool) {
        match self {
            Self::Custom(t) => t.select(selected),
            Self::Echo { previous } if !selected => *previous = 0,
            Self::RegisterFile { command, .. } => *command = None,
            Self::Nor { flash, storage } => flash.set_selected(selected, storage),
            _ => {}
        }
    }

    pub fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        let mosi = mosi & mask(bits);
        let result = match self {
            Self::St7789(d) => {
                d.write(mosi, bits);
                0
            }
            Self::Loopback => mosi,
            Self::Custom(t) => t.exchange(mosi, bits),
            Self::Echo { previous } => std::mem::replace(previous, mosi),
            Self::RegisterFile { command, regs } => {
                if bits != 8 {
                    return 0;
                }
                if let Some((addr, read)) = command {
                    let reg = &mut regs.as_flattened_mut()[*addr as usize];
                    *addr = addr.wrapping_add(1);
                    if *read {
                        *reg as u16
                    } else {
                        *reg = mosi as u8;
                        0
                    }
                } else {
                    *command = Some((mosi as u8 & 127, mosi & 128 != 0));
                    0
                }
            }
            Self::Nor { flash, storage } => {
                flash.shift(mosi.into(), bits, 1, LineLevels::default(), storage) as u16
            }
        };
        result & mask(bits)
    }
}

/// Pad keys assigned by the controller wiring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpiRoute {
    pub sck: u16,
    pub mosi: Option<u16>,
    pub miso: Option<u16>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpiLinks {
    pub sck: bool,
    pub mosi: bool,
    pub miso: bool,
}

impl SpiLinks {
    pub const ALL: Self = Self {
        sck: true,
        mosi: true,
        miso: true,
    };
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub model: SpiComponent,
    pub cs: Option<u16>,
    pub selected: bool,
    pub route: Option<SpiRoute>,
    pub links: SpiLinks,
    pub ever_routed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpiPort {
    components: Vec<Attachment>,
    has_routes: bool,
    pub idle_miso: u16,
    /// Number of frames with multiple drivers. Contention resolves by wired AND.
    pub conflicts: u64,
}

impl Default for SpiPort {
    fn default() -> Self {
        Self {
            components: Vec::new(),
            has_routes: false,
            idle_miso: u16::MAX,
            conflicts: 0,
        }
    }
}

impl SpiPort {
    /// An absent CS means permanently selected. Pin keys are local to the SoC.
    pub fn attach(&mut self, model: SpiComponent, cs: Option<u16>) -> usize {
        self.add(model, cs, None)
    }

    pub fn attach_routed(
        &mut self,
        model: SpiComponent,
        cs: Option<u16>,
        route: SpiRoute,
    ) -> usize {
        self.add(model, cs, Some(route))
    }

    fn add(&mut self, mut model: SpiComponent, cs: Option<u16>, route: Option<SpiRoute>) -> usize {
        self.has_routes |= route.is_some();
        let selected = cs.is_none();
        model.select(selected);
        let i = self.components.len();
        self.components.push(Attachment {
            model,
            cs,
            selected,
            route,
            ever_routed: route.is_none(),
            links: if route.is_some() {
                SpiLinks::default()
            } else {
                SpiLinks::ALL
            },
        });
        i
    }

    pub fn has_routes(&self) -> bool {
        self.has_routes
    }

    /// Sync through the route change tick before updating the links.
    pub fn refresh_links(&mut self, mut f: impl FnMut(&SpiRoute) -> SpiLinks) {
        for d in &mut self.components {
            if let Some(route) = &d.route {
                d.links = f(route);
                d.links.mosi &= route.mosi.is_some();
                d.links.miso &= route.miso.is_some();
                d.ever_routed |= d.links.sck
                    && (route.mosi.is_none() || d.links.mosi)
                    && (route.miso.is_none() || d.links.miso);
            }
        }
    }

    pub fn components(&self) -> &[Attachment] {
        &self.components
    }

    pub fn component_mut(&mut self, i: usize) -> Option<&mut SpiComponent> {
        self.components.get_mut(i).map(|a| &mut a.model)
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    pub fn set_cs_level(&mut self, pin_key: u16, high: bool) {
        for d in &mut self.components {
            if d.cs == Some(pin_key) && d.selected == high {
                d.selected = !high;
                d.model.select(!high);
            }
        }
    }

    pub fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        self.exchange_routed(mosi, bits, |_, v| v, |_| {})
    }

    pub fn exchange_routed(
        &mut self,
        mosi: u16,
        bits: u8,
        map: impl Fn(SpiRoute, u16) -> u16,
        mut drive: impl FnMut(u16),
    ) -> u16 {
        let mut drivers = 0;
        let mut result = mask(bits);
        for d in &mut self.components {
            if d.selected && d.links.sck {
                let input = if d.links.mosi {
                    d.route.map_or(mosi, |r| map(r, mosi))
                } else {
                    u16::MAX
                };
                let output = d.model.exchange(input, bits);
                if d.links.miso {
                    if let Some(pin) = d.route.and_then(|r| r.miso) {
                        drive(pin);
                    }
                    drivers += 1;
                    result &= output;
                }
            }
        }
        if drivers > 1 {
            self.conflicts = self.conflicts.saturating_add(1)
        }
        if drivers == 0 {
            result & self.idle_miso
        } else {
            result
        }
    }
}

impl RestoreState for SpiComponent {
    fn validate_restored(&self) -> Result<(), StateError> {
        match self {
            Self::St7789(d) => d.validate_restored()?,
            Self::Nor { flash, storage } => {
                flash.validate_restored()?;
                if storage.len() != flash.capacity {
                    return Err(StateError::InvalidState("SPI NOR storage".into()));
                }
            }
            Self::RegisterFile {
                regs,
                command: Some((addr, _)),
            } if usize::from(*addr) >= regs.as_flattened().len() => {
                return Err(StateError::InvalidState("SPI register address".into()));
            }
            _ => {}
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

impl RestoreState for SpiPort {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.has_routes != self.components.iter().any(|d| d.route.is_some()) {
            return Err(StateError::InvalidState("SPI route cache".into()));
        }
        for d in &self.components {
            d.model.validate_restored()?;
            let valid_links = match d.route {
                None => d.links == SpiLinks::ALL,
                Some(route) => {
                    (!d.links.mosi || route.mosi.is_some())
                        && (!d.links.miso || route.miso.is_some())
                }
            };
            if !valid_links {
                return Err(StateError::InvalidState("SPI links".into()));
            }
            if (d.cs.is_none() && !d.selected)
                || match &d.model {
                    SpiComponent::Nor { flash, .. } => flash.selected() != d.selected,
                    SpiComponent::RegisterFile { command, .. } => !d.selected && command.is_some(),
                    SpiComponent::Echo { previous } => !d.selected && *previous != 0,
                    SpiComponent::Custom(_) | SpiComponent::St7789(_) | SpiComponent::Loopback => {
                        false
                    }
                }
            {
                return Err(StateError::InvalidState("SPI selection".into()));
            }
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}

pub trait SpiHost {
    fn attach_spi(&mut self, target: Box<dyn SpiTarget>) -> Result<usize, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routed_lines() {
        let mut p = SpiPort {
            idle_miso: 0x55,
            ..Default::default()
        };
        let route = SpiRoute {
            sck: 1,
            mosi: Some(2),
            miso: Some(3),
        };
        p.attach_routed(SpiComponent::echo(), None, route);
        assert!(p.has_routes());
        assert_eq!(p.exchange(42, 8), 0x55);
        p.refresh_links(|_| SpiLinks {
            sck: true,
            mosi: false,
            miso: true,
        });
        assert_eq!(p.exchange(42, 8), 0);
        assert_eq!(p.exchange(42, 8), 255);
        p.refresh_links(|_| SpiLinks {
            sck: true,
            mosi: true,
            miso: false,
        });
        assert_eq!(p.exchange(42, 8), 0x55);
        p.refresh_links(|_| SpiLinks::ALL);
        assert_eq!(p.exchange(12, 8), 42);
        let i = p.attach(SpiComponent::Loopback, None);
        p.refresh_links(|_| SpiLinks {
            sck: true,
            mosi: true,
            miso: false,
        });
        assert_eq!(p.exchange(13, 8), 13);
        assert_eq!(p.conflicts, 0);
        p.validate_restored().unwrap();
        p.components[i].links.sck = false;
        assert!(p.validate_restored().is_err());
    }

    #[test]
    fn selection_and_contention() {
        let mut port = SpiPort::default();
        assert!(port.is_empty());
        assert_eq!(port.exchange(0, 5), 31);
        let i = port.attach(SpiComponent::echo(), Some(1));
        assert!(port.component_mut(i).is_some());
        assert_eq!(port.exchange(0, 16), 65535);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(0x1a, 4), 0);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(12, 8), 10);
        port.attach(SpiComponent::Loopback, None);
        assert_eq!(port.exchange(10, 8), 8);
        assert_eq!(port.conflicts, 1);
        port.set_cs_level(1, true);
        assert_eq!(port.exchange(0x1234, 16), 0x1234);
        port.set_cs_level(1, false);
        assert_eq!(port.exchange(255, 8), 0);
        assert_eq!(port.components().len(), 2);
    }

    #[test]
    fn registers() {
        // Non-byte frames must leave the command boundary intact.
        let mut d = SpiComponent::register_file();
        d.select(true);
        assert_eq!(d.exchange(1, 4), 0);
        for byte in [127, 42, 43] {
            assert_eq!(d.exchange(byte, 8), 0);
        }
        d.select(false);
        d.select(true);
        assert_eq!(d.exchange(255, 8), 0);
        assert_eq!(d.exchange(0, 8), 42);
        assert_eq!(d.exchange(0, 8), 43);
    }

    #[test]
    fn jedec() {
        let mut p = SpiPort::default();
        p.attach(SpiComponent::nor(), None);
        p.exchange(0x9f, 8);
        assert_eq!(p.exchange(0, 16), 0xef40);
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::state::RestoreState;

    #[test]
    fn selection_and_storage_must_match() {
        let mut p = SpiPort::default();
        p.attach(SpiComponent::Loopback, None);
        p.components[0].selected = false;
        assert!(p.validate_restored().is_err());
        p.components[0].selected = true;
        p.attach(SpiComponent::nor(), Some(2));
        p.validate_restored().unwrap();
        p.components[1].selected = true;
        assert!(p.validate_restored().is_err());
        p.components[1].selected = false;
        let SpiComponent::Nor { storage, .. } = &mut p.components[1].model else {
            unreachable!()
        };
        storage.pop();
        assert!(p.validate_restored().is_err());
    }

    #[test]
    fn deselection_clears_frame_state() {
        for model in [SpiComponent::echo(), SpiComponent::register_file()] {
            let mut p = SpiPort::default();
            p.attach(model, Some(0));
            p.set_cs_level(0, false);
            p.exchange(42, 8);
            p.validate_restored().unwrap();
            p.components[0].selected = false;
            assert!(p.validate_restored().is_err());
            p.components[0].selected = true;
            p.set_cs_level(0, true);
            p.validate_restored().unwrap();
        }
    }

    #[test]
    fn register_cursor_wraps_after_restore() {
        let mut d = SpiComponent::register_file();
        d.exchange(127, 8);
        for _ in 127..255 {
            d.exchange(0, 8);
        }
        d.validate_restored().unwrap();
        d.exchange(42, 8);
        assert!(matches!(
            d,
            SpiComponent::RegisterFile {
                command: Some((0, false)),
                ..
            }
        ));
    }
}
